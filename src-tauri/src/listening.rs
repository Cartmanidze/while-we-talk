//! What listening does when Whisper fails: start it anew, decode the phrase once more, skip it, or give up.
//! No threads and no window here: `start_listening` supplies both, the tests a fake Whisper.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use crate::audio::AudioSource;
use crate::core::SpeechLanguage;
use crate::early::{self, EarlyTexts, Heard, Job, WorkQueue};
use crate::journal::{self, Part};
use crate::transcription::Transcription;

/// Restarts allowed within a window of time.
pub struct RestartLimit {
    most: usize,
    window: Duration,
    /// The moments of the restarts counted, the oldest first.
    counted: Vec<Instant>,
}

impl RestartLimit {
    pub fn new(most: usize, window: Duration) -> Self { RestartLimit { most, window, counted: Vec::new() } }
    /// Counts a restart at `now` when fewer than `most` were counted within `window` before it.
    /// False: one too many, and it is not counted.
    pub fn allow(&mut self, now: Instant) -> bool {
        let window = self.window;
        // A restart counts while `now - moment < window`. Older ones are forgotten.
        self.counted.retain(|&moment| now.saturating_duration_since(moment) < window);
        if self.counted.len() >= self.most { return false; }
        self.counted.push(now);
        true
    }
}

pub const WHISPER_RESTARTS: usize = 3;
pub const WHISPER_WINDOW: Duration = Duration::from_secs(10 * 60);
/// The pauses before the second and the third start of Whisper.
pub const START_PAUSES: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(5)];

/// What the recogniser needs of Whisper. `lib.rs` gives the worker of `Backend`, tests a fake.
pub trait Whisper {
    fn transcribe(&mut self, source: AudioSource, samples: &[f32], playback: &[f32], hint: &str, language: SpeechLanguage) -> Result<Transcription, String>;
    /// A concurrent failure may already have been recovered by the other lane.
    fn recovered(&self) -> bool { false }
    /// Whether the worker that runs now runs on the graphics card.
    fn on_graphics_card(&self) -> bool;
    /// Closes the broken worker and starts a new one with the settings `prepare_audio` uses. Err: why it did not start.
    fn restart(&mut self) -> Result<(), String>;
    /// Waits before the next start. False when the app closes meanwhile: no more starts.
    fn wait(&mut self, pause: Duration) -> bool;
}

/// What one job came to.
pub enum Outcome {
    /// A closed phrase with its text, which may be empty.
    Heard(Heard),
    /// An early copy, decoded or skipped: nothing to show.
    Nothing,
    /// A phrase Whisper failed on twice: skipped, and the next phrase of its source has the mark.
    // Only the tests read the fields: `Decoder` itself writes the journal line of the skipped phrase.
    #[cfg_attr(not(test), allow(dead_code))]
    Skipped { source: AudioSource, sound: Duration, error: String },
    /// Whisper does not start or fails again and again: listening stops with this message.
    Stop(String),
}

/// The recogniser of one listening: the early texts, the restarts of Whisper, the marks a failure leaves.
pub struct Decoder<W: Whisper> {
    whisper: W,
    texts: EarlyTexts,
    restarts: Arc<Mutex<RestartLimit>>,
    queue: Arc<WorkQueue>,
}

impl<W: Whisper> Decoder<W> {
    pub fn new(whisper: W, queue: Arc<WorkQueue>) -> Self {
        Decoder { whisper, texts: EarlyTexts::default(),
            restarts: Arc::new(Mutex::new(RestartLimit::new(WHISPER_RESTARTS, WHISPER_WINDOW))), queue }
    }

    pub fn partner(&self, whisper: W) -> Self {
        Decoder { whisper, texts: EarlyTexts::default(), restarts: self.restarts.clone(), queue: self.queue.clone() }
    }

    /// Decodes one job. After a failure Whisper starts anew and a phrase is decoded once more; a second failure skips it.
    /// Whisper that does not start, or fails again and again, stops listening.
    pub fn decode(&mut self, mut job: Job, hint: &str, language: SpeechLanguage) -> Outcome {
        // The fields one by one: the closure below takes Whisper and its restarts while `early::decode` holds the texts.
        let Self { whisper, texts, restarts, queue } = self;
        // The job goes to `early::decode` whole, so a phrase leaves its source and length here first.
        let (source, playback, phrase) = match &mut job {
            Job::Phrase(phrase) => (phrase.source, std::mem::take(&mut phrase.playback), Some((phrase.source, early::length(phrase)))),
            // On the processor a copy would only hold up the phrases.
            Job::Early(_) if !whisper.on_graphics_card() => return Outcome::Nothing,
            Job::Early(copy) => (copy.source, std::mem::take(&mut copy.playback), None),
        };
        let kind = if phrase.is_some() { "фраза" } else { "копия" };
        // Set where the closure gives up: Stop, or Skipped after the second failure on the phrase.
        let mut gave_up: Option<Outcome> = None;
        let decoded = early::decode(job, hint, language, texts, |samples| {
            let failure = match whisper.transcribe(source, samples, &playback, hint, language) { Ok(result) => return Ok(result), Err(failure) => failure };
            // A failure leaves the worker dead: a new one comes first, whatever becomes of this job.
            if let Err(message) = recover_whisper(whisper, restarts, kind, &failure) {
                gave_up = Some(Outcome::Stop(message));
                return Err(failure);
            }
            // A copy is not decoded again: its phrase comes anyway.
            let Some((source, sound)) = phrase else { return Err(failure) };
            let failure = match whisper.transcribe(source, samples, &playback, hint, language) { Ok(result) => return Ok(result), Err(failure) => failure };
            gave_up = Some(match recover_whisper(whisper, restarts, kind, &failure) {
                Err(message) => Outcome::Stop(message),
                Ok(()) => {
                    queue.mark_next(source);
                    journal::write(Part::Whisper, "фраза пропущена", &[("источник", journal::source(source).to_owned()), ("звук", journal::sound(sound))]);
                    Outcome::Skipped { source, sound, error: failure.clone() }
                }
            });
            Err(failure)
        });
        match decoded {
            Ok(Some(heard)) => {
                // An empty text shows nothing, so its mark goes on to the next phrase of its source.
                if heard.phrase.unreliable && heard.result.text.trim().is_empty() { queue.mark_next(heard.phrase.source); }
                Outcome::Heard(heard)
            }
            Ok(None) => Outcome::Nothing,
            // Only a copy fails without giving up: Whisper is new again, and a copy is never decoded twice.
            Err(_) => gave_up.unwrap_or(Outcome::Nothing),
        }
    }

    /// For tests.
    #[cfg(test)]
    pub fn whisper(&self) -> &W { &self.whisper }
}

/// Whisper failed on a job of `kind`: a new Whisper, within the limit of restarts. Err: the message listening stops with.
fn recover_whisper(whisper: &mut impl Whisper, restarts: &Mutex<RestartLimit>, kind: &str, failure: &str) -> Result<(), String> {
    let mut restarts = restarts.lock().unwrap();
    if whisper.recovered() { return Ok(()); }
    journal::write(Part::Whisper, "сбой", &[("задание", kind.to_owned()), ("причина", failure.to_owned())]);
    let started = if restarts.allow(Instant::now()) {
        start_whisper(whisper).map_err(|error| format!("Whisper не запускается: {error}. Слушание остановлено."))
    } else {
        Err(format!("Whisper падает снова и снова: {failure}. Слушание остановлено."))
    };
    if let Err(message) = &started { journal::write(Part::Whisper, "остановка", &[("причина", message.clone())]); }
    started
}

/// Starts Whisper anew: three tries at most, `START_PAUSES` between them. Err: why the last try failed.
fn start_whisper(whisper: &mut impl Whisper) -> Result<(), String> {
    let mut pauses = START_PAUSES.into_iter();
    let mut attempt = 1;
    loop {
        journal::write(Part::Whisper, "запуск", &[("попытка", attempt.to_string())]);
        let error = match whisper.restart() { Ok(()) => return Ok(()), Err(error) => error };
        journal::write(Part::Whisper, "не запустился", &[("причина", error.clone())]);
        // No pause is left after the third try, and a refused pause means the app closes: no more starts.
        if !pauses.next().is_some_and(|pause| whisper.wait(pause)) { return Err(error); }
        attempt += 1;
    }
}

pub const CAPTURE_RESTARTS: usize = 3;
pub const CAPTURE_WINDOW: Duration = Duration::from_secs(60);
pub const CAPTURE_PAUSE: Duration = Duration::from_secs(1);
/// How long closing the window waits for the queue.
pub const CLOSE_WAIT: Duration = Duration::from_secs(20);

/// False for errors that come before any device opens: «Выбери микрофон или системный звук»
/// and «Некорректный идентификатор аудиоустройства». A restart would not mend them.
pub fn mended_by_restart(error: &str) -> bool {
    !matches!(error, "Выбери микрофон или системный звук" | "Некорректный идентификатор аудиоустройства")
}

/// Runs one capture after another until listening ends.
/// `run` starts a capture and handles its events until it ends: Err is a failure of the capture.
/// Ok: listening ended because `stopped` said so. Err: the message listening stops with.
pub fn keep_capturing(sources: &[AudioSource], queue: &WorkQueue, stopped: impl Fn() -> bool,
    mut run: impl FnMut() -> Result<(), String>, mut restarting: impl FnMut(&str), mut wait: impl FnMut(Duration) -> bool) -> Result<(), String> {
    let mut limit = RestartLimit::new(CAPTURE_RESTARTS, CAPTURE_WINDOW);
    loop {
        let ended = run();
        // A stop wins over whatever the capture came to.
        if stopped() { return Ok(()); }
        let reason = match ended {
            Err(error) if !mended_by_restart(&error) => return Err(error),
            Err(error) => error,
            Ok(()) => "Захват звука остановился сам".to_owned(),
        };
        if !limit.allow(Instant::now()) {
            return Err(format!("Звук прерывается снова и снова: {reason}. Слушание остановлено."));
        }
        restarting(&reason);
        // A refused pause means listening ends meanwhile: no new capture, no marks.
        if !wait(CAPTURE_PAUSE) { return Ok(()); }
        // Sound was lost while the capture was down: the first phrase of each source after it may lack a start.
        for &source in sources { queue.mark_arriving(source); }
    }
}

/// Phrases waiting for Whisper from which the lag shows.
pub const LAG_FROM: usize = 3;

/// What troubles listening now. Lives in `AppState`; `notice` is what the window shows instead of «Слушаю».
#[derive(Clone, Debug, Default)]
pub struct Issues {
    pub capture: bool,
    pub whisper: bool,
    pub stopping: bool,
    /// The phrases waiting for Whisper now.
    waiting: usize,
    lagging: bool,
}

impl Issues {
    /// The phrases waiting for Whisper now. Some(true) when a lag starts, Some(false) when it ends.
    pub fn waiting(&mut self, phrases: usize) -> Option<bool> {
        self.waiting = phrases;
        if !self.lagging && phrases >= LAG_FROM {
            self.lagging = true;
            Some(true)
        } else if self.lagging && phrases == 0 {
            self.lagging = false;
            Some(false)
        } else {
            None
        }
    }

    /// The most urgent first: capture, Whisper, stopping, lag. None: «Слушаю».
    pub fn notice(&self) -> Option<Notice> {
        let (text, trouble) = if self.capture {
            ("Звук прервался, включаю снова…".to_owned(), true)
        } else if self.whisper {
            ("Перезапускаю Whisper…".to_owned(), true)
        } else if self.stopping && self.waiting > 0 {
            (format!("Дорасшифровываю: {}", waiting_phrases(self.waiting)), false)
        } else if self.stopping {
            ("Сохраняю последнюю фразу…".to_owned(), false)
        } else if self.lagging {
            (format!("Распознавание отстаёт: {}", waiting_phrases(self.waiting)), true)
        } else {
            return None;
        };
        Some(Notice { text, trouble })
    }
}

/// The line under the listening button.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Notice {
    pub text: String,
    /// Shown in the colour of errors. Finishing the queue at a stop is no trouble.
    pub trouble: bool,
}

/// «ждёт 1 фраза», «ждут 4 фразы», «ждут 5 фраз».
pub fn waiting_phrases(count: usize) -> String {
    let (verb, noun) = match (count % 100, count % 10) {
        (11..=14, _) => ("ждут", "фраз"),
        (_, 1) => ("ждёт", "фраза"),
        (_, 2..=4) => ("ждут", "фразы"),
        _ => ("ждут", "фраз"),
    };
    format!("{verb} {count} {noun}")
}

/// The status and the red bar once listening has ended. `error`: why it stopped, if not by the button.
/// `unsaved`: why the last save failed, if one more try failed too. With both, the bar says both.
pub fn end_of_listening(error: Option<String>, unsaved: Option<String>) -> (String, Option<String>) {
    let status = match (&error, &unsaved) {
        (None, None) => "Расшифровка остановлена. Разговор сохранён.",
        (None, Some(_)) => "Расшифровка остановлена. Последние фразы не сохранены на диск",
        (Some(_), None) => "Расшифровка прервалась",
        (Some(_), Some(_)) => "Расшифровка прервалась. Последние фразы не сохранены на диск",
    };
    let unsaved = unsaved.map(|reason| format!("Не удалось сохранить комнату: {reason}"));
    let bar = match (error, unsaved) {
        (Some(error), Some(unsaved)) => {
            // One sentence after the other: a point goes after the error unless it ends a sentence itself.
            let error = error.trim_end();
            let point = if error.ends_with(['.', '!', '?', '…']) { "" } else { "." };
            Some(format!("{error}{point} {unsaved}"))
        }
        (error, unsaved) => error.or(unsaved),
    };
    (status.to_owned(), bar)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use crate::audio::{AudioSegment, EarlyCopy};
    /// Whisper that answers from a script: each `transcribe` takes the next reply, each `restart` the next start.
    #[derive(Default)]
    struct Fake { replies: VecDeque<Result<&'static str, &'static str>>, starts: VecDeque<Result<(), &'static str>>,
                  processor: bool, closing: bool, calls: usize, restarts: usize, pauses: Vec<Duration> }
    impl Whisper for Fake {
        fn transcribe(&mut self, _: AudioSource, _: &[f32], _: &[f32], _: &str, _: SpeechLanguage) -> Result<Transcription, String> {
            self.calls += 1;
            let reply = self.replies.pop_front().expect("an unexpected call of Whisper");
            reply.map(|text| Transcription { text: text.into(), seconds: 0.1, language: "ru".into() }).map_err(String::from)
        }
        fn on_graphics_card(&self) -> bool { !self.processor }
        fn restart(&mut self) -> Result<(), String> { self.restarts += 1; self.starts.pop_front().expect("an unexpected start").map_err(String::from) }
        fn wait(&mut self, pause: Duration) -> bool { self.pauses.push(pause); !self.closing }
    }
    fn phrase(source: AudioSource, unreliable: bool) -> AudioSegment {
        let now = Instant::now();
        AudioSegment { source, playback: vec![], samples: vec![0.1; 6400], sample_rate: crate::audio::SAMPLE_RATE, started_at: now,
                       speech_end: now, ready_at: now, unreliable, early: None }
    }
    fn copy() -> EarlyCopy { EarlyCopy { id: 1, source: AudioSource::System, playback: vec![], samples: vec![0.1; 3200], closes_at: Instant::now() + Duration::from_secs(1) } }
    fn decoder(fake: Fake) -> (Decoder<Fake>, Arc<WorkQueue>) { let queue = Arc::new(WorkQueue::default()); (Decoder::new(fake, queue.clone()), queue) }
    fn decode(decoder: &mut Decoder<Fake>, job: Job) -> Outcome { decoder.decode(job, "", SpeechLanguage::Ru) }
    /// Closes the queue and tells, for each phrase that waited, its source and whether it has the mark.
    fn marks(queue: &WorkQueue) -> Vec<(AudioSource, bool)> {
        queue.close();
        std::iter::from_fn(|| match queue.next() { Some(Job::Phrase(p)) => Some((p.source, p.unreliable)), _ => None }).collect()
    }
    fn text(outcome: Outcome) -> String { match outcome { Outcome::Heard(heard) => heard.result.text, _ => panic!("no phrase came") } }

    #[test]
    fn three_restarts_fit_in_the_window_and_the_fourth_waits_for_the_first_to_leave_it() {
        let (mut limit, t) = (RestartLimit::new(3, Duration::from_secs(600)), Instant::now());
        let at = |seconds| t + Duration::from_secs(seconds);
        assert!(limit.allow(at(0)) && limit.allow(at(1)) && limit.allow(at(2)));
        assert!(!limit.allow(at(3)), "the fourth within ten minutes");
        assert!(limit.allow(at(600)), "the first restart has left the window");
        assert!(!limit.allow(at(600)), "the refused one was not counted, the other three are");
    }
    #[test]
    fn a_phrase_whisper_failed_on_is_decoded_again_after_a_restart() {
        let (mut decoder, _) = decoder(Fake { replies: [Err("сбой"), Ok("Привет")].into(), starts: [Ok(())].into(), ..Fake::default() });
        assert_eq!(text(decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false)))), "Привет");
        let fake = decoder.whisper();
        assert_eq!((fake.calls, fake.restarts, fake.pauses.len()), (2, 1, 0));
    }
    #[test]
    fn a_phrase_that_fails_twice_is_skipped_and_marks_the_next_phrase_of_its_source() {
        let (mut decoder, queue) = decoder(Fake { replies: [Err("сбой"), Err("снова")].into(), starts: [Ok(()), Ok(())].into(), ..Fake::default() });
        queue.push_phrase(phrase(AudioSource::Microphone, false));
        queue.push_phrase(phrase(AudioSource::System, false));
        match decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false))) {
            Outcome::Skipped { source, sound, error } => assert_eq!((source, sound, error.as_str()), (AudioSource::System, Duration::from_millis(400), "снова")),
            _ => panic!("the phrase is not skipped"),
        }
        assert_eq!(decoder.whisper().restarts, 2);
        assert_eq!(marks(&queue), [(AudioSource::Microphone, false), (AudioSource::System, true)]);
    }
    #[test]
    fn whisper_that_does_not_start_is_tried_three_times_then_listening_stops() {
        let (mut decoder, _) = decoder(Fake { replies: [Err("сбой")].into(), starts: [Err("нет CUDA"), Err("нет CUDA"), Err("нет памяти")].into(), ..Fake::default() });
        match decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false))) {
            Outcome::Stop(message) => assert_eq!(message, "Whisper не запускается: нет памяти. Слушание остановлено."),
            _ => panic!("listening goes on"),
        }
        assert_eq!(decoder.whisper().pauses, [Duration::from_secs(2), Duration::from_secs(5)]);
    }
    #[test]
    fn both_sources_share_the_same_restart_budget() {
        let failing = || Fake { replies: [Err("lost")].into(), starts: [Ok(())].into(), ..Fake::default() };
        let (mut output, _) = decoder(failing());
        let mut mic = output.partner(failing());
        for i in 0..4 {
            let (lane, source) = if i % 2 == 0 { (&mut output, AudioSource::System) }
                                 else { (&mut mic, AudioSource::Microphone) };
            if i >= 2 { lane.whisper.replies.push_back(Err("lost")); }
            if i == 2 { lane.whisper.starts.push_back(Ok(())); }
            let job = Job::Early(EarlyCopy { source, ..copy() });
            let outcome = decode(lane, job);
            assert_eq!(matches!(outcome, Outcome::Stop(_)), i == 3);
        }
        assert_eq!(output.whisper.restarts + mic.whisper.restarts, 3);
    }

    #[test]
    fn the_fourth_whisper_failure_in_ten_minutes_stops_listening() {
        let replies = [Err("сбой"), Ok("1"), Err("сбой"), Ok("2"), Err("сбой"), Ok("3"), Err("опять")];
        let (mut decoder, _) = decoder(Fake { replies: replies.into(), starts: [Ok(()), Ok(()), Ok(())].into(), ..Fake::default() });
        for expected in ["1", "2", "3"] { assert_eq!(text(decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false)))), expected); }
        match decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false))) {
            Outcome::Stop(message) => assert_eq!(message, "Whisper падает снова и снова: опять. Слушание остановлено."),
            _ => panic!("listening goes on"),
        }
        assert_eq!(decoder.whisper().restarts, 3);
    }
    #[test]
    fn a_failure_on_an_early_copy_restarts_whisper_but_is_neither_retried_nor_marked() {
        let (mut decoder, queue) = decoder(Fake { replies: [Err("сбой")].into(), starts: [Ok(())].into(), ..Fake::default() });
        assert!(matches!(decode(&mut decoder, Job::Early(copy())), Outcome::Nothing));
        assert_eq!((decoder.whisper().calls, decoder.whisper().restarts), (1, 1));
        queue.push_phrase(phrase(AudioSource::System, false));
        assert_eq!(marks(&queue), [(AudioSource::System, false)]);
    }
    #[test]
    fn copies_are_skipped_while_whisper_runs_on_the_processor() {
        let (mut decoder, _) = decoder(Fake { processor: true, ..Fake::default() });
        assert!(matches!(decode(&mut decoder, Job::Early(copy())), Outcome::Nothing));
        assert_eq!(decoder.whisper().calls, 0);
    }
    #[test]
    fn a_marked_phrase_that_comes_out_empty_passes_its_mark_on() {
        let (mut decoder, queue) = decoder(Fake { replies: [Ok("  ")].into(), ..Fake::default() });
        assert_eq!(text(decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, true)))).trim(), "");
        queue.push_phrase(phrase(AudioSource::Microphone, false));
        queue.push_phrase(phrase(AudioSource::System, false));
        assert_eq!(marks(&queue), [(AudioSource::Microphone, false), (AudioSource::System, true)]);
    }
    #[test]
    fn a_closing_app_gets_no_more_whisper_starts() {
        let (mut decoder, _) = decoder(Fake { replies: [Err("сбой")].into(), starts: [Err("Приложение закрывается")].into(), closing: true, ..Fake::default() });
        match decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false))) {
            Outcome::Stop(message) => assert_eq!(message, "Whisper не запускается: Приложение закрывается. Слушание остановлено."),
            _ => panic!("listening goes on"),
        }
        assert_eq!(decoder.whisper().restarts, 1, "the pause refused at once: no second start");
    }
    #[test]
    fn whisper_that_does_not_start_after_a_second_failure_stops_listening_and_skips_nothing() {
        let (mut decoder, queue) = decoder(Fake { replies: [Err("сбой"), Err("снова")].into(), starts: [Ok(()), Err("нет CUDA"), Err("нет CUDA"), Err("нет памяти")].into(), ..Fake::default() });
        queue.push_phrase(phrase(AudioSource::Microphone, false));
        queue.push_phrase(phrase(AudioSource::System, false));
        match decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false))) {
            Outcome::Stop(message) => assert_eq!(message, "Whisper не запускается: нет памяти. Слушание остановлено."),
            _ => panic!("listening goes on"),
        }
        assert_eq!(decoder.whisper().restarts, 4, "one start after the first failure, three after the second");
        assert_eq!(decoder.whisper().pauses, [Duration::from_secs(2), Duration::from_secs(5)]);
        assert_eq!(marks(&queue), [(AudioSource::Microphone, false), (AudioSource::System, false)]);
    }
    #[test]
    fn a_second_failure_on_a_phrase_with_no_restarts_left_stops_listening() {
        let replies = [Err("сбой"), Ok("1"), Err("сбой"), Ok("2"), Err("сбой"), Err("опять")];
        let (mut decoder, _) = decoder(Fake { replies: replies.into(), starts: [Ok(()), Ok(()), Ok(())].into(), ..Fake::default() });
        for expected in ["1", "2"] { assert_eq!(text(decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false)))), expected); }
        match decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false))) {
            Outcome::Stop(message) => assert_eq!(message, "Whisper падает снова и снова: опять. Слушание остановлено."),
            _ => panic!("listening goes on"),
        }
        assert_eq!(decoder.whisper().restarts, 3, "the third restart came after the first failure on this phrase");
    }

    /// What `keep_capturing` did with a script of captures: its result, the failures it showed, the pauses it took.
    fn capture(script: Vec<Result<(), &'static str>>, stop_after: usize, waits: bool, queue: &WorkQueue) -> (Result<(), String>, Vec<String>, Vec<Duration>) {
        let (runs, stopped) = (std::cell::Cell::new(0), std::cell::Cell::new(false));
        let mut script: VecDeque<_> = script.into();
        let (mut shown, mut pauses) = (vec![], vec![]);
        let result = keep_capturing(&[AudioSource::Microphone, AudioSource::System], queue, || stopped.get(),
            || { runs.set(runs.get() + 1); if runs.get() >= stop_after { stopped.set(true); } script.pop_front().expect("an unexpected capture").map_err(String::from) },
            |reason| shown.push(reason.to_owned()), |pause| { pauses.push(pause); waits });
        (result, shown, pauses)
    }

    #[test]
    fn a_failed_capture_starts_again_after_a_second_and_marks_the_first_phrase_of_each_source() {
        let queue = WorkQueue::default();
        let (result, shown, pauses) = capture(vec![Err("Аудиоустройство не ответило при запуске"), Ok(())], 2, true, &queue);
        assert_eq!((result, shown, pauses), (Ok(()), vec!["Аудиоустройство не ответило при запуске".to_owned()], vec![CAPTURE_PAUSE]));
        for source in [AudioSource::System, AudioSource::System, AudioSource::Microphone, AudioSource::Microphone] { queue.push_phrase(phrase(source, false)); }
        assert_eq!(marks(&queue), [(AudioSource::System, true), (AudioSource::System, false), (AudioSource::Microphone, true), (AudioSource::Microphone, false)]);
    }
    #[test]
    fn the_fourth_capture_failure_within_a_minute_stops_listening() {
        // A capture that ends by itself is a failure too.
        let script = vec![Ok(()), Err("Поток аудиоустройства аварийно завершился"), Err("Поток аудиоустройства аварийно завершился"), Err("Поток аудиоустройства аварийно завершился")];
        let (result, shown, pauses) = capture(script, usize::MAX, true, &WorkQueue::default());
        assert_eq!(result, Err("Звук прерывается снова и снова: Поток аудиоустройства аварийно завершился. Слушание остановлено.".to_owned()));
        assert_eq!((shown[0].as_str(), shown.len(), pauses.len()), ("Захват звука остановился сам", 3, 3));
    }
    #[test]
    fn a_stop_during_the_pause_or_before_the_failure_ends_listening_without_a_restart() {
        let queue = WorkQueue::default();
        assert_eq!(capture(vec![Err("Получатель звука закрыт")], 1, true, &queue), (Ok(()), vec![], vec![]));
        let (result, _, pauses) = capture(vec![Err("Поток аудиоустройства аварийно завершился")], usize::MAX, false, &queue);
        assert_eq!((result, pauses), (Ok(()), vec![CAPTURE_PAUSE]));
        queue.push_phrase(phrase(AudioSource::System, false));
        assert_eq!(marks(&queue), [(AudioSource::System, false)], "no new capture, no mark");
    }
    #[test]
    fn the_device_choice_and_a_bad_device_id_are_never_restarted() {
        for error in ["Выбери микрофон или системный звук", "Некорректный идентификатор аудиоустройства"] {
            assert_eq!(capture(vec![Err(error)], usize::MAX, true, &WorkQueue::default()), (Err(error.to_owned()), vec![], vec![]));
        }
    }
    #[test]
    fn the_lag_shows_from_three_waiting_phrases_until_the_queue_is_empty() {
        let mut issues = Issues::default();
        assert_eq!((issues.waiting(2), issues.notice()), (None, None));
        assert_eq!(issues.waiting(3), Some(true));
        assert_eq!(issues.notice(), Some(Notice { text: "Распознавание отстаёт: ждут 3 фразы".into(), trouble: true }));
        assert_eq!(issues.waiting(1), None);
        assert_eq!(issues.notice().unwrap().text, "Распознавание отстаёт: ждёт 1 фраза");
        assert_eq!(issues.waiting(0), Some(false));
        assert_eq!(issues.notice(), None);
    }
    #[test]
    fn the_most_urgent_notice_is_shown() {
        let mut issues = Issues { capture: true, whisper: true, ..Issues::default() };
        issues.waiting(5);
        assert_eq!(issues.notice().unwrap().text, "Звук прервался, включаю снова…");
        issues.capture = false;
        assert_eq!(issues.notice().unwrap().text, "Перезапускаю Whisper…");
        issues.whisper = false; issues.stopping = true;
        assert_eq!(issues.notice(), Some(Notice { text: "Дорасшифровываю: ждут 5 фраз".into(), trouble: false }));
        issues.waiting(0);
        assert_eq!(issues.notice(), Some(Notice { text: "Сохраняю последнюю фразу…".into(), trouble: false }));
    }
    #[test]
    fn waiting_phrases_agree_with_their_number() {
        let said: Vec<String> = [1, 2, 4, 5, 11, 12, 21, 22, 25, 111].into_iter().map(waiting_phrases).collect();
        assert_eq!(said, ["ждёт 1 фраза", "ждут 2 фразы", "ждут 4 фразы", "ждут 5 фраз", "ждут 11 фраз", "ждут 12 фраз",
                          "ждёт 21 фраза", "ждут 22 фразы", "ждут 25 фраз", "ждут 111 фраз"]);
    }
    #[test]
    fn the_end_of_listening_never_says_saved_when_the_last_save_failed() {
        let end = |error: Option<&str>, unsaved: Option<&str>| end_of_listening(error.map(String::from), unsaved.map(String::from));
        assert_eq!(end(None, None), ("Расшифровка остановлена. Разговор сохранён.".into(), None));
        assert_eq!(end(None, Some("Диск заполнен")), ("Расшифровка остановлена. Последние фразы не сохранены на диск".into(), Some("Не удалось сохранить комнату: Диск заполнен".into())));
        assert_eq!(end(Some("Whisper не запускается: x. Слушание остановлено."), None), ("Расшифровка прервалась".into(), Some("Whisper не запускается: x. Слушание остановлено.".into())));
        assert_eq!(end(Some("сбой"), Some("Диск заполнен")), ("Расшифровка прервалась. Последние фразы не сохранены на диск".into(), Some("сбой. Не удалось сохранить комнату: Диск заполнен".into())));
    }
    #[test]
    fn a_stop_that_leaves_the_room_unsaved_shows_both_troubles_in_the_red_bar() {
        assert_eq!(end_of_listening(Some("Whisper падает снова и снова: сбой. Слушание остановлено.".into()), Some("нет места".into())).1,
            Some("Whisper падает снова и снова: сбой. Слушание остановлено. Не удалось сохранить комнату: нет места".into()));
        assert_eq!(end_of_listening(Some("Поток распознавания неожиданно завершился".into()), Some("нет места".into())).1,
            Some("Поток распознавания неожиданно завершился. Не удалось сохранить комнату: нет места".into()));
        // The spaces at the end of the error go: one space between the two.
        assert_eq!(end_of_listening(Some("Звук прерывается снова и снова!  ".into()), Some("нет места".into())).1,
            Some("Звук прерывается снова и снова! Не удалось сохранить комнату: нет места".into()));
    }
    #[test]
    fn failures_on_early_copies_use_up_the_restart_limit() {
        let replies = [Err("сбой"), Err("сбой"), Err("сбой"), Err("опять")];
        let (mut decoder, _) = decoder(Fake { replies: replies.into(), starts: [Ok(()), Ok(()), Ok(())].into(), ..Fake::default() });
        for _ in 0..3 { assert!(matches!(decode(&mut decoder, Job::Early(copy())), Outcome::Nothing)); }
        assert_eq!(decoder.whisper().restarts, 3, "Whisper started anew after each copy");
        match decode(&mut decoder, Job::Phrase(phrase(AudioSource::System, false))) {
            Outcome::Stop(message) => assert!(message.starts_with("Whisper падает снова и снова:"), "{message}"),
            _ => panic!("listening goes on"),
        }
        assert_eq!((decoder.whisper().calls, decoder.whisper().restarts), (4, 3), "no fourth start");
    }
}
