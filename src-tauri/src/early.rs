//! What the recogniser takes next, and when the text of an early copy may stand for its phrase.
//! No Whisper and no window here: `start_listening` supplies both.
use std::collections::VecDeque;
use std::sync::{mpsc, Condvar, Mutex};
use std::time::{Duration, Instant};
use crate::audio::{AudioSegment, AudioSource, EarlyCopy};
use crate::core::SpeechLanguage;
use crate::transcription::Transcription;

/// Sound that may wait for the recogniser. Beyond it the oldest waiting phrase is dropped.
pub const MAX_WAITING_SOUND: Duration = Duration::from_secs(300);

/// Closed phrases and their sound. The early copy is never counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Amount { pub phrases: usize, pub sound: Duration }

/// The length of a phrase: samples × 10⁹ / sample_rate nanoseconds, counted in integers.
pub fn length(phrase: &AudioSegment) -> Duration {
    let nanos = phrase.samples.len() as u128 * 1_000_000_000 / u128::from(phrase.sample_rate.max(1));
    Duration::from_nanos(nanos as u64)
}

/// One piece of work for the recogniser.
pub enum Job {
    /// A phrase the pause has closed: its text goes to the room.
    Phrase(AudioSegment),
    /// A phrase the pause has not closed yet: its text only waits for the phrase.
    Early(EarlyCopy),
}

/// Closed phrases in arrival order, and at most one early copy per source.
#[derive(Default)]
pub struct Work {
    phrases: VecDeque<AudioSegment>,
    early: VecDeque<EarlyCopy>,
    closed: bool,
    aborted: bool,
    previous: Option<mpsc::Receiver<()>>,
    /// The next phrase of the microphone / of the computer's sound to come takes the mark.
    mark_microphone: bool,
    mark_system: bool,
}

impl Work {
    fn pending(&mut self, source: AudioSource) -> &mut bool {
        match source { AudioSource::Microphone => &mut self.mark_microphone, AudioSource::System => &mut self.mark_system }
    }
    /// A closed phrase joins the queue and takes the mark that waits for its source.
    /// While more than `MAX_WAITING_SOUND` waits, the oldest phrase is dropped, never the one just pushed,
    /// and the next phrase of its source gets the mark (`mark_next`). Some: what was dropped.
    /// An early copy of this very phrase that still waits is dropped: its text can no longer come in time.
    pub fn push_phrase(&mut self, mut phrase: AudioSegment) -> Option<Amount> {
        self.early.retain(|copy| Some(copy.id) != phrase.early);
        if std::mem::take(self.pending(phrase.source)) { phrase.unreliable = true; }
        self.phrases.push_back(phrase);
        let mut dropped = Amount::default();
        while self.phrases.len() > 1 && self.waiting().sound > MAX_WAITING_SOUND {
            let Some(oldest) = self.phrases.pop_front() else { break };
            dropped.phrases += 1;
            dropped.sound += length(&oldest);
            self.mark_next(oldest.source);
        }
        (dropped.phrases > 0).then_some(dropped)
    }
    /// What waits now.
    pub fn waiting(&self) -> Amount {
        Amount { phrases: self.phrases.len(), sound: self.phrases.iter().map(length).sum() }
    }
    /// The first waiting phrase of `source` gets the mark; with none waiting, the next one to come.
    pub fn mark_next(&mut self, source: AudioSource) {
        match self.phrases.iter_mut().find(|phrase| phrase.source == source) {
            Some(phrase) => phrase.unreliable = true,
            None => *self.pending(source) = true,
        }
    }
    /// The next phrase of `source` to come gets the mark; the ones already waiting do not.
    pub fn mark_arriving(&mut self, source: AudioSource) { *self.pending(source) = true; }
    /// Removes every waiting phrase and the early copy. What was removed.
    pub fn drain(&mut self) -> Amount {
        let removed = self.waiting();
        self.phrases.clear();
        self.early.clear();
        removed
    }
    /// The newest early copy replaces the one that waits. Never fails.
    pub fn offer_early(&mut self, copy: EarlyCopy) {
        if !self.closed {
            self.early.retain(|old| old.source != copy.source);
            self.early.push_back(copy);
        }
    }
    /// No more work will come. The phrases that wait are still handed out, the early copy is dropped.
    pub fn close(&mut self) {
        self.closed = true;
        self.early.clear();
    }
    /// Phrases first. An early copy goes only when no phrase waits, and is dropped instead once `now >= closes_at`:
    /// by then its phrase has closed or gone on.
    #[cfg(test)]
    fn take(&mut self, now: Instant) -> Option<Job> { self.take_for(None, now) }

    fn take_for(&mut self, lane: Option<AudioSource>, now: Instant) -> Option<Job> {
        let matches = |source| lane.is_none_or(|wanted| wanted == source);
        if let Some(phrase) = self.phrases.front() {
            // Assign publication order before either lane starts decoding.
            if matches(phrase.source) { return self.phrases.pop_front().map(Job::Phrase); }
            if self.phrases.iter().any(|phrase| matches(phrase.source)) { return None; }
        }
        self.early.retain(|copy| now < copy.closes_at);
        let index = self.early.iter().position(|copy| matches(copy.source))?;
        self.early.remove(index).map(Job::Early)
    }
    /// Closed, and every phrase is handed out.
    pub fn finished(&self) -> bool { self.closed && self.phrases.is_empty() }
}

/// Only publication is ordered. Dropping this turn releases the next one even on
/// an empty result, a skipped phrase or unwinding. Early copies never take a turn.
#[derive(Default)]
pub struct Turn {
    previous: Option<mpsc::Receiver<()>>,
    _release: Option<mpsc::Sender<()>>,
}
impl Turn {
    pub fn wait(&self) {
        if let Some(previous) = &self.previous { let _ = previous.recv(); }
    }
}

/// `Work` shared between the listening thread, which fills it, and the recogniser, which waits on it.
#[derive(Default)]
pub struct WorkQueue {
    work: Mutex<Work>,
    wake: Condvar,
}

impl WorkQueue {
    pub fn push_phrase(&self, phrase: AudioSegment) -> Option<Amount> {
        let dropped = self.work.lock().unwrap().push_phrase(phrase);
        self.wake.notify_all();
        dropped
    }
    pub fn waiting(&self) -> Amount { self.work.lock().unwrap().waiting() }
    pub fn mark_next(&self, source: AudioSource) { self.work.lock().unwrap().mark_next(source); }
    pub fn mark_arriving(&self, source: AudioSource) { self.work.lock().unwrap().mark_arriving(source); }
    /// Wakes the recogniser: once the queue is closed, `next` gives None.
    pub fn drain(&self) -> Amount {
        let removed = self.work.lock().unwrap().drain();
        self.wake.notify_all();
        removed
    }
    pub fn offer_early(&self, copy: EarlyCopy) {
        self.work.lock().unwrap().offer_early(copy);
        self.wake.notify_all();
    }
    pub fn close(&self) {
        self.work.lock().unwrap().close();
        self.wake.notify_all();
    }
    #[cfg(test)]
    pub fn next(&self) -> Option<Job> {
        self.next_for(None).map(|(job, _)| job)
    }
    /// A failed lane must never strand its partner behind a phrase only it could take.
    pub fn abort(&self) {
        self.work.lock().unwrap().aborted = true;
        self.wake.notify_all();
    }
    pub fn next_for(&self, lane: Option<AudioSource>) -> Option<(Job, Turn)> {
        let mut work = self.work.lock().unwrap();
        loop {
            if work.aborted || work.finished() { return None; }
            if let Some(job) = work.take_for(lane, Instant::now()) {
                let turn = if lane.is_some() && matches!(job, Job::Phrase(_)) {
                    let (release, next) = mpsc::channel();
                    Turn { previous: work.previous.replace(next), _release: Some(release) }
                } else { Turn::default() };
                self.wake.notify_all();
                return Some((job, turn));
            }
            work = self.wake.wait(work).unwrap();
        }
    }
}

/// The text of an early copy, with what it was decoded with.
struct EarlyText {
    id: u64,
    hint: String,
    language: SpeechLanguage,
    result: Transcription,
}

/// The latest text of an early copy of each source. The microphone and the computer's sound never share one:
/// a copy of the one must not displace the text the other still waits to use.
#[derive(Default)]
pub struct EarlyTexts {
    microphone: Option<EarlyText>,
    system: Option<EarlyText>,
}

impl EarlyTexts {
    fn slot(&mut self, source: AudioSource) -> &mut Option<EarlyText> {
        match source { AudioSource::Microphone => &mut self.microphone, AudioSource::System => &mut self.system }
    }
}

/// What a closed phrase came to.
pub struct Heard {
    pub phrase: AudioSegment,
    pub result: Transcription,
    /// The text is the text of the early copy: Whisper was not called for the phrase.
    pub early_text: bool,
}

/// One step of the recogniser. An early copy only leaves its text in `texts`: Ok(None), nothing to show.
/// A closed phrase takes the text of its own early copy if the hint and the room language are still the same,
/// and is decoded by `transcribe` otherwise. A text is used once.
pub fn decode(job: Job, hint: &str, language: SpeechLanguage, texts: &mut EarlyTexts,
    transcribe: impl FnOnce(&[f32]) -> Result<Transcription, String>) -> Result<Option<Heard>, String> {
    match job {
        Job::Early(copy) => {
            let result = transcribe(&copy.samples)?;
            *texts.slot(copy.source) = Some(EarlyText { id: copy.id, hint: hint.to_owned(), language, result });
            Ok(None)
        }
        Job::Phrase(phrase) => {
            let slot = texts.slot(phrase.source);
            // The text of this very copy leaves the slot, usable or not: no later phrase carries its number.
            let own = if slot.as_ref().is_some_and(|text| Some(text.id) == phrase.early) { slot.take() } else { None };
            let early = own.filter(|text| text.hint == hint && text.language == language).map(|text| text.result);
            let early_text = early.is_some();
            let result = match early { Some(result) => result, None => transcribe(&phrase.samples)? };
            Ok(Some(Heard { phrase, result, early_text }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn phrase(source: AudioSource, early: Option<u64>) -> AudioSegment {
        let now = Instant::now();
        AudioSegment { source, playback: vec![], samples: vec![0.1; 6400], sample_rate: crate::audio::SAMPLE_RATE, started_at: now,
                       speech_end: now, ready_at: now, unreliable: false, early }
    }
    fn copy(id: u64, closes_at: Instant) -> EarlyCopy { EarlyCopy { id, source: AudioSource::System, playback: vec![], samples: vec![0.2; 3200], closes_at } }
    fn text(text: &str) -> Transcription { Transcription { text: text.into(), seconds: 0.1, language: "ru".into() } }
    /// What `take` handed out: a phrase with the number it carries, or an early copy with its own number.
    fn kind(job: Option<Job>) -> Option<(&'static str, Option<u64>)> {
        job.map(|job| match job { Job::Phrase(phrase) => ("phrase", phrase.early), Job::Early(copy) => ("early", Some(copy.id)) })
    }
    #[test]
    fn closed_phrases_go_first_and_in_the_order_they_came() {
        let (mut work, now) = (Work::default(), Instant::now());
        work.push_phrase(phrase(AudioSource::System, None));
        work.offer_early(copy(7, now + Duration::from_millis(400)));
        work.push_phrase(phrase(AudioSource::Microphone, Some(3)));
        assert_eq!(kind(work.take(now)), Some(("phrase", None)));
        assert_eq!(kind(work.take(now)), Some(("phrase", Some(3))));
        assert_eq!(kind(work.take(now)), Some(("early", Some(7))));
        assert_eq!(kind(work.take(now)), None);
    }
    #[test]
    fn both_sources_can_start_before_their_pause_ends() {
        let (mut work, now) = (Work::default(), Instant::now());
        work.offer_early(copy(11, now + Duration::from_secs(1)));
        work.offer_early(EarlyCopy { source: AudioSource::Microphone, ..copy(12, now + Duration::from_secs(1)) });
        assert_eq!(kind(work.take(now)), Some(("early", Some(11))));
        assert_eq!(kind(work.take(now)), Some(("early", Some(12))));
    }

    #[test]
    fn both_lanes_take_work_but_publish_closed_phrases_in_order() {
        let queue = WorkQueue::default();
        queue.push_phrase(phrase(AudioSource::Microphone, None));
        queue.push_phrase(phrase(AudioSource::System, None));
        queue.close();
        let (_, first) = queue.next_for(Some(AudioSource::Microphone)).unwrap();
        let (_, second) = queue.next_for(Some(AudioSource::System)).unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            tx.send("decoded").unwrap();
            second.wait();
            tx.send("published").unwrap();
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), "decoded");
        assert!(rx.try_recv().is_err());
        drop(first);
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), "published");
        worker.join().unwrap();
        assert!(queue.next_for(Some(AudioSource::System)).is_none());
    }

    #[test]
    fn a_failed_lane_releases_its_partner_and_preserves_the_undecoded_count() {
        let queue = std::sync::Arc::new(WorkQueue::default());
        queue.push_phrase(phrase(AudioSource::Microphone, None));
        let other = queue.clone();
        let waiting = std::thread::spawn(move || other.next_for(Some(AudioSource::System)).is_none());
        queue.abort();
        assert!(waiting.join().unwrap());
        assert_eq!(queue.drain().phrases, 1);
    }
    #[test]
    fn the_newest_copy_replaces_the_one_that_waits() {
        let (mut work, now) = (Work::default(), Instant::now());
        work.offer_early(copy(1, now + Duration::from_millis(400)));
        work.offer_early(copy(2, now + Duration::from_millis(400)));
        assert_eq!(kind(work.take(now)), Some(("early", Some(2))));
        assert_eq!(kind(work.take(now)), None);
    }
    #[test]
    fn a_copy_is_not_decoded_once_the_pause_of_its_phrase_has_run_out() {
        let (mut work, now) = (Work::default(), Instant::now());
        work.offer_early(copy(1, now + Duration::from_millis(400)));
        // By then the phrase has closed or gone on: either way the copy is of no use.
        assert_eq!(kind(work.take(now + Duration::from_millis(400))), None);
        assert_eq!(kind(work.take(now)), None, "a stale copy is dropped, not kept for later");
    }
    #[test]
    fn a_closed_phrase_drops_only_its_own_waiting_copy() {
        let (mut work, now) = (Work::default(), Instant::now());
        work.offer_early(copy(7, now + Duration::from_millis(400)));
        work.push_phrase(phrase(AudioSource::System, Some(7)));
        assert_eq!(kind(work.take(now)), Some(("phrase", Some(7))));
        assert_eq!(kind(work.take(now)), None);
        work.offer_early(copy(8, now + Duration::from_millis(400)));
        work.push_phrase(phrase(AudioSource::Microphone, None));
        assert_eq!(kind(work.take(now)), Some(("phrase", None)));
        assert_eq!(kind(work.take(now)), Some(("early", Some(8))));
    }
    /// Takes every waiting phrase: whether each has the mark.
    fn marks(work: &mut Work) -> Vec<bool> {
        std::iter::from_fn(|| match work.take(Instant::now()) { Some(Job::Phrase(phrase)) => Some(phrase.unreliable), _ => None }).collect()
    }
    fn long(source: AudioSource) -> AudioSegment { AudioSegment { samples: vec![0.1; 20 * crate::audio::SAMPLE_RATE as usize], ..phrase(source, None) } }

    #[test]
    fn the_seventh_waiting_phrase_is_kept_and_copies_do_not_count() {
        let (mut work, now) = (Work::default(), Instant::now());
        work.offer_early(copy(1, now + Duration::from_millis(400)));
        for _ in 0..7 { assert_eq!(work.push_phrase(phrase(AudioSource::System, None)), None); }
        assert_eq!(work.waiting(), Amount { phrases: 7, sound: Duration::from_millis(2800) });
        for _ in 0..7 { assert_eq!(kind(work.take(now)), Some(("phrase", None))); }
        assert_eq!(kind(work.take(now)), Some(("early", Some(1))));
        assert_eq!(work.waiting(), Amount::default());
    }
    #[test]
    fn beyond_five_minutes_the_oldest_phrase_goes_and_the_next_of_its_own_source_is_marked() {
        let mut work = Work::default();
        work.push_phrase(long(AudioSource::Microphone));
        for _ in 0..14 { assert_eq!(work.push_phrase(long(AudioSource::System)), None, "five minutes still fit"); }
        assert_eq!(work.push_phrase(long(AudioSource::System)), Some(Amount { phrases: 1, sound: Duration::from_secs(20) }));
        assert_eq!(work.waiting(), Amount { phrases: 15, sound: Duration::from_secs(300) });
        assert_eq!(marks(&mut work), [false; 15], "no phrase of the microphone waits: the mark waits for the next one");
        work.push_phrase(phrase(AudioSource::System, None));
        work.push_phrase(phrase(AudioSource::Microphone, None));
        work.push_phrase(phrase(AudioSource::Microphone, None));
        assert_eq!(marks(&mut work), [false, true, false]);
    }
    #[test]
    fn a_mark_goes_to_the_first_waiting_phrase_of_its_source_or_else_to_the_next_to_come() {
        let mut work = Work::default();
        work.push_phrase(phrase(AudioSource::Microphone, None));
        work.push_phrase(phrase(AudioSource::System, None));
        work.push_phrase(phrase(AudioSource::System, None));
        work.mark_next(AudioSource::System);
        assert_eq!(marks(&mut work), [false, true, false]);
        work.mark_next(AudioSource::Microphone);
        work.push_phrase(phrase(AudioSource::System, None));
        work.push_phrase(phrase(AudioSource::Microphone, None));
        work.push_phrase(phrase(AudioSource::Microphone, None));
        assert_eq!(marks(&mut work), [false, true, false]);
    }
    #[test]
    fn a_mark_for_an_arriving_phrase_passes_over_the_waiting_ones() {
        let mut work = Work::default();
        work.push_phrase(phrase(AudioSource::System, None));
        work.mark_arriving(AudioSource::System);
        work.push_phrase(phrase(AudioSource::System, None));
        assert_eq!(marks(&mut work), [false, true]);
    }
    #[test]
    fn draining_says_what_was_removed_and_ends_the_recogniser() {
        let (queue, now) = (WorkQueue::default(), Instant::now());
        queue.push_phrase(phrase(AudioSource::System, None));
        queue.push_phrase(phrase(AudioSource::Microphone, None));
        queue.offer_early(copy(1, now + Duration::from_millis(400)));
        queue.close();
        assert_eq!(queue.drain(), Amount { phrases: 2, sound: Duration::from_millis(800) });
        assert!(queue.next().is_none());
    }
    #[test]
    fn after_closing_the_phrases_still_come_out_and_the_copy_does_not() {
        let (mut work, now) = (Work::default(), Instant::now());
        work.push_phrase(phrase(AudioSource::System, None));
        work.offer_early(copy(1, now + Duration::from_millis(400)));
        work.close();
        assert!(!work.finished());
        assert_eq!(kind(work.take(now)), Some(("phrase", None)));
        assert_eq!(kind(work.take(now)), None);
        assert!(work.finished());
    }
    #[test]
    fn the_recogniser_waits_for_work_and_ends_when_listening_ends() {
        let queue = std::sync::Arc::new(WorkQueue::default());
        let worker = { let queue = queue.clone(); std::thread::spawn(move || (kind(queue.next()), kind(queue.next()))) };
        std::thread::sleep(Duration::from_millis(50));
        queue.push_phrase(phrase(AudioSource::System, None));
        queue.close();
        assert_eq!(worker.join().unwrap(), (Some(("phrase", None)), None));
    }
    #[test]
    fn the_text_of_an_early_copy_serves_its_closed_phrase_without_whisper() {
        let (mut texts, now, mut calls) = (EarlyTexts::default(), Instant::now(), 0);
        // The copy only leaves its text behind: nothing to show yet.
        let early = decode(Job::Early(copy(7, now)), "SSR", SpeechLanguage::Ru, &mut texts, |samples| { calls += 1; assert_eq!(samples.len(), 3200); Ok(text("Привет")) });
        assert!(early.unwrap().is_none());
        let heard = decode(Job::Phrase(phrase(AudioSource::System, Some(7))), "SSR", SpeechLanguage::Ru, &mut texts, |_| { calls += 1; Ok(text("Whisper again")) }).unwrap().unwrap();
        assert_eq!((heard.result.text.as_str(), heard.early_text, calls), ("Привет", true, 1));
        // The text is used once.
        let again = decode(Job::Phrase(phrase(AudioSource::System, Some(7))), "SSR", SpeechLanguage::Ru, &mut texts, |_| Ok(text("Заново"))).unwrap().unwrap();
        assert_eq!((again.result.text.as_str(), again.early_text), ("Заново", false));
    }
    #[test]
    fn an_early_text_is_refused_when_anything_it_was_decoded_with_has_changed() {
        // (the number the phrase carries, its source, the hint, the room language)
        let cases = [(Some(8), AudioSource::System, "SSR", SpeechLanguage::Ru),      // the copy of another phrase
                     (None, AudioSource::System, "SSR", SpeechLanguage::Ru),         // the copy was cancelled
                     (Some(7), AudioSource::Microphone, "SSR", SpeechLanguage::Ru),  // the other source
                     (Some(7), AudioSource::System, "SSR, спринт", SpeechLanguage::Ru),
                     (Some(7), AudioSource::System, "SSR", SpeechLanguage::RuEn)];
        for (early, source, hint, language) in cases {
            let mut texts = EarlyTexts::default();
            decode(Job::Early(copy(7, Instant::now())), "SSR", SpeechLanguage::Ru, &mut texts, |_| Ok(text("Пробный"))).unwrap();
            let heard = decode(Job::Phrase(phrase(source, early)), hint, language, &mut texts, |_| Ok(text("Обычный"))).unwrap().unwrap();
            assert_eq!((heard.result.text.as_str(), heard.early_text), ("Обычный", false), "{early:?} {source:?} {hint} {language:?}");
        }
    }
    #[test]
    fn each_source_keeps_its_own_early_text() {
        let mut texts = EarlyTexts::default();
        let microphone = EarlyCopy { source: AudioSource::Microphone, ..copy(2, Instant::now()) };
        decode(Job::Early(copy(1, Instant::now())), "", SpeechLanguage::Ru, &mut texts, |_| Ok(text("Собеседник"))).unwrap();
        decode(Job::Early(microphone), "", SpeechLanguage::Ru, &mut texts, |_| Ok(text("Я"))).unwrap();
        let heard = decode(Job::Phrase(phrase(AudioSource::System, Some(1))), "", SpeechLanguage::Ru, &mut texts, |_| Ok(text("Whisper"))).unwrap().unwrap();
        assert_eq!((heard.result.text.as_str(), heard.early_text), ("Собеседник", true));
    }
    #[test]
    fn a_whisper_failure_on_a_copy_is_a_failure_like_on_a_phrase() {
        for job in [Job::Early(copy(1, Instant::now())), Job::Phrase(phrase(AudioSource::System, None))] {
            let result = decode(job, "", SpeechLanguage::Ru, &mut EarlyTexts::default(), |_| Err("Локальный Whisper: сбой".to_string()));
            assert_eq!(result.err().as_deref(), Some("Локальный Whisper: сбой"));
        }
    }
}
