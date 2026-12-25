//! Turbo on a graphics card of NVIDIA: what the person has chosen, what the app knows about it, and what the window shows.
//! It decides whether recognition starts on the card, and goes on without the card when the card lets it down.
use crate::core::AppState;
use crate::graphics_card::GraphicsCard;
use crate::journal::{self, Part};
use crate::model_download::Failure;
use crate::recognition::{Cause, StartFailure, OWN_MODEL};
use crate::transcription::WarmupResult;
use crate::turbo_files::Files;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::{fs, io};

/// The name of Turbo for the worker: the model `large-v3-turbo` in the quick decoding of phrases.
const TURBO: &str = "large-v3-turbo-fast";
/// The ways the card may calculate in, the better one first.
const WAYS: [&str; 2] = ["int8_float16", "int8_float32"];

/// Why the card let Turbo down.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    NoCard, CardMemory, WrongText, LibraryBroken, ModelBroken, NoMemory,
    /// Also one that only a later version of the app knows.
    #[serde(other)]
    NoAnswer,
}

impl Reason {
    /// None: the card is not to blame, and the processor would not do better.
    pub fn of(cause: &Cause) -> Option<Self> {
        Some(match cause {
            Cause::NoCard => Self::NoCard,
            Cause::CardMemory => Self::CardMemory,
            Cause::WrongText => Self::WrongText,
            Cause::LibraryBroken => Self::LibraryBroken,
            Cause::NoModel | Cause::ModelBroken { .. } => Self::ModelBroken,
            Cause::NoMemory => Self::NoMemory,
            Cause::NoAnswer | Cause::Other => Self::NoAnswer,
            Cause::NoPython | Cause::NoWorker | Cause::NotStarted | Cause::DiedAtOnce | Cause::NoPackage | Cause::NoLibrary | Cause::NoDevices => return None,
        })
    }
    pub fn text(self) -> &'static str {
        match self {
            Self::NoCard => "Windows сейчас не видит видеокарту NVIDIA.",
            Self::CardMemory => "Не хватило памяти видеокарты. Закрой игры и другие программы, которые её занимают.",
            Self::WrongText => "Эта видеокарта расшифровала проверочную запись с ошибками.",
            Self::LibraryBroken | Self::ModelBroken => "Файлы Turbo повреждены.",
            Self::NoMemory => "Не хватило памяти, чтобы загрузить модель. Закрой лишние программы.",
            Self::NoAnswer => "Видеокарта не ответила. Подробности записаны в журнал.",
        }
    }
}

/// What recognition starts with on the card: the folder of the libraries and the ways to try, in their order.
pub struct Graphics { pub folder: PathBuf, pub ways: String }

impl Graphics {
    /// The libraries of the app. `way`: the one that worked the last time goes first.
    pub fn of(files: &Files, way: Option<&str>) -> Self {
        let mut ways = WAYS;
        ways.sort_by_key(|one| way != Some(one));
        Self { folder: files.libraries_folder(), ways: ways.join(",") }
    }
}

/// What the settings show, and often the main window too.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "stage", rename_all = "camelCase")]
pub enum Stage {
    /// `name`: of the card.
    Offer { saved: u64, total: u64, name: String },
    /// Comes right after the usual model.
    Queued { saved: u64, total: u64 },
    Downloading { saved: u64, total: u64, retrying: bool },
    Checking, CheckingCard,
    DownloadFailed { reason: String, saved: u64, total: u64 },
    /// The card did not pass the check, so the model did not come.
    Refused { reason: String },
    /// Turbo starts as soon as listening ends.
    Waiting,
    /// Turbo is here, but recognition itself does not work: its own card says why.
    Resting,
    Starting,
    /// `name`: of the card, once the driver has told it.
    Working { name: Option<String> },
    Off,
    /// Turbo is here, but the card let it down. `again`: its files are to be downloaded anew.
    Failed { reason: String, again: bool },
    /// Why Turbo cannot be installed here.
    NoCard, OldDriver, OldCard,
}

/// `card`: the main window shows it now. `locked`: of its buttons only "Отменить" works now.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View { #[serde(flatten)] pub stage: Stage, pub card: bool, pub locked: bool }

/// A button of the card or of the settings.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action { Install, DownloadAgain, Cancel, Dismiss, Retry, SwitchOn, SwitchOff, Remove }

impl View {
    pub fn allows(&self, action: Action) -> bool {
        use Action::*;
        let buttons: &[Action] = match &self.stage {
            Stage::Offer { .. } => &[Install, Dismiss],
            Stage::Downloading { .. } => &[Cancel],
            Stage::DownloadFailed { .. } | Stage::Refused { .. } => &[Retry, Dismiss],
            Stage::Working { .. } => &[SwitchOff, Remove],
            Stage::Off => &[SwitchOn, Remove],
            Stage::Failed { again: false, .. } => &[Retry, SwitchOff, Remove],
            Stage::Failed { again: true, .. } => &[DownloadAgain, SwitchOff, Remove],
            Stage::Queued { .. } | Stage::Checking | Stage::CheckingCard | Stage::Waiting | Stage::Resting | Stage::Starting | Stage::NoCard | Stage::OldDriver | Stage::OldCard => &[],
        };
        buttons.contains(&action) && (!self.locked || action == Cancel)
    }
}

/// What a press of a button leaves to the app.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Next {
    Nothing,
    /// The usual model is not here yet, and Turbo comes after it. `fresh`: a torn one is taken away first.
    UsualFirst { fresh: bool },
    /// The installation begins or goes on.
    Download,
    Cancel,
    /// Recognition starts anew, if the one that runs is not the one that should.
    Restart,
}

/// How the installation goes on.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Loading { saved: u64, retrying: bool },
    /// The sums, and the libraries out of their package.
    Checking,
    CheckingCard,
    /// The card has read the phrase in this way. The model comes next, now or in another run of the app.
    CardReads { way: String },
}

/// What the installation came to.
#[derive(Clone, Debug, PartialEq)]
pub enum End { Ready, Cancelled, Failed(Failure), Refused(Reason) }

type Started<T> = Result<(T, WarmupResult), StartFailure>;

pub struct Turbo {
    /// None outside Windows: there is no Turbo by a button.
    files: Option<Files>,
    known: Mutex<Known>,
}

#[derive(Default)]
struct Known {
    kept: Kept,
    /// How much of Turbo is on the disk. Counted when it changes: the view is asked for many times a second.
    saved: u64,
    card_asked: bool,
    /// None: the driver has not answered yet. Some(None): there is no card of NVIDIA.
    card: Option<Option<GraphicsCard>>,
    /// Turbo was asked for, and the usual model comes first.
    queued: bool,
    /// The step of the installation that goes on now.
    doing: Option<Step>,
    /// The main window offered Turbo no more when this download was asked for.
    declined: bool,
    /// Why the last download failed, until the person has read it.
    download_failed: Option<String>,
    /// The card was refused in this run, and the person has not read it yet.
    refused_now: bool,
    /// Why the card is not tried again in this run.
    failed: Option<Reason>,
    /// The person has asked for Turbo and waits for its start.
    awaited: bool,
    starting: bool,
    /// The recognition that works now is Turbo.
    runs: bool,
    /// A talk goes on with Turbo on the processor: the card let it down, and the usual model is gone or torn.
    stopgap: bool,
}

/// What outlives the app, in the file `turbo.json`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// The main window offers Turbo no more.
    dismissed: bool,
    installed: bool,
    off: bool,
    /// "Удалить" was pressed, and the files are still here.
    removing: bool,
    /// The way in which the card read the phrase.
    way: Option<String>,
    /// Why the card did not pass the check.
    refused: Option<Reason>,
}
const KEPT: &str = "turbo.json";

impl Known {
    /// Turbo is here, and nothing speaks against it.
    fn wants_turbo(&self) -> bool { self.kept.installed && !self.kept.off && self.failed.is_none() }
    /// The buttons rest: a talk goes on, or recognition is busy with itself.
    fn rests(&self, state: &AppState) -> bool {
        if state.listening { return true; }
        match &state.recognition {
            None => !state.audio_ready,
            // The usual model comes first then.
            Some(card) if card.offers_download(true) => false,
            // Turbo that is here may be switched on, whatever is wrong with the usual model.
            Some(card) => !(self.kept.installed && card.waits_for_the_person()),
        }
    }
}

impl Turbo {
    pub fn open(files: Option<Files>) -> Self {
        let mut known = Known::default();
        if let Some(files) = &files {
            // A file that cannot be read counts as none: Turbo is offered, and what is on the disk does not come again.
            known.kept = fs::read(files.whisper.join(KEPT)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
            known.saved = files.saved();
        }
        Self { files, known: Mutex::new(known) }
    }

    /// None outside Windows.
    pub fn files(&self) -> Option<&Files> { self.files.as_ref() }

    /// Writes down what outlives the app. If that fails, the choice acts until the app closes.
    fn keep(&self, kept: &Kept) {
        let Some(files) = &self.files else { return };
        let written = (|| -> io::Result<()> {
            let (file, temp) = (files.whisper.join(KEPT), files.whisper.join("turbo.tmp"));
            fs::create_dir_all(&files.whisper)?;
            fs::write(&temp, serde_json::to_vec_pretty(kept)?)?;
            fs::rename(temp, file)
        })();
        if let Err(error) = written { journal::write(Part::Whisper, "выбор о Turbo не записан", &[(journal::RAW, error.to_string())]); }
    }

    /// What there is to say about Turbo. None: nothing, neither in the settings nor in the main window.
    pub fn view(&self, state: &AppState) -> Option<View> {
        let known = self.known.lock().unwrap();
        let (stage, card) = stage(self.files.as_ref()?, &known, state)?;
        // The card about recognition itself comes first, and during listening the window is for the talk.
        Some(View { stage, card: card && !state.listening && state.recognition.is_none(), locked: known.rests(state) })
    }

    /// Starts recognition. `launch` starts the worker with a model: Turbo on the card, or the usual one on the processor.
    /// When the card lets Turbo down, recognition starts without it at once. `in_a_talk`: the worker has gone in the middle
    /// of one.
    pub fn start<T>(&self, in_a_talk: bool, mut launch: impl FnMut(Option<&Graphics>, &str) -> Started<T>) -> Started<T> {
        self.known.lock().unwrap().stopgap = false;
        if let Some(graphics) = self.begin() {
            let result = self.lost_files().map_or_else(|| launch(Some(&graphics), TURBO), Err);
            match &result {
                Err(failure) if Reason::of(&failure.cause).is_some() => self.give_up(failure),
                _ => { self.came_to(&result); return result; }
            }
        }
        self.known.lock().unwrap().runs = false;
        let usual = launch(None, OWN_MODEL);
        let gone = matches!(&usual, Err(failure) if matches!(failure.cause, Cause::NoModel | Cause::ModelBroken { .. }));
        if !(in_a_talk && gone && self.files.as_ref().is_some_and(Files::model_ready)) { return usual; }
        // Slow, but the rest of the talk is not lost.
        self.known.lock().unwrap().stopgap = true;
        launch(None, TURBO)
    }
    /// None: this start is not for the card.
    fn begin(&self) -> Option<Graphics> {
        let files = self.files.as_ref()?;
        let mut known = self.known.lock().unwrap();
        if !known.wants_turbo() { return None; }
        known.starting = true;
        Some(Graphics::of(files, known.kept.way.as_deref()))
    }
    /// The worker would name them too, but a library that is cut short may hang it.
    fn lost_files(&self) -> Option<StartFailure> {
        let files = self.files.as_ref()?;
        let cause = if !files.libraries_ready() { Cause::LibraryBroken }
            else if !files.model_ready() { Cause::ModelBroken { own: true } }
            else { return None; };
        Some(StartFailure { cause, raw: format!("файлов нет или они другой длины: {}", files.whisper.display()) })
    }
    /// The start of Turbo is over. If it failed, the card is not to blame.
    fn came_to<T>(&self, result: &Started<T>) {
        let mut known = self.known.lock().unwrap();
        (known.starting, known.awaited, known.runs) = (false, false, result.is_ok());
        if let Ok((_, WarmupResult { way: Some(way), .. })) = result {
            if known.kept.way.as_ref() != Some(way) { known.kept.way = Some(way.clone()); self.keep(&known.kept); }
        }
    }
    /// The card is not tried again until the person asks for it or the app opens anew.
    fn give_up(&self, failure: &StartFailure) {
        let mut known = self.known.lock().unwrap();
        known.failed = Some(Reason::of(&failure.cause).unwrap_or(Reason::NoAnswer));
        (known.starting, known.awaited, known.runs) = (false, false, false);
        journal::write(Part::Whisper, "переход на процессор", &[("причина", failure.cause.code().to_owned()), (journal::RAW, failure.raw.clone())]);
    }
    /// The worker is gone in the middle of listening. Nothing changes when it was not Turbo. `why`: what is known of the cause.
    pub fn let_down(&self, why: Option<&StartFailure>) {
        if !self.known.lock().unwrap().runs { return; }
        match why { Some(failure) => self.give_up(failure), None => self.give_up(&StartFailure { cause: Cause::NoAnswer, raw: String::new() }) }
    }
    /// The worker that runs now is not the one that should: Turbo is ready and does not run, or runs and should not.
    pub fn needs_a_restart(&self) -> bool {
        let known = self.known.lock().unwrap();
        known.wants_turbo() != known.runs || known.stopgap
    }

    /// True until the driver has answered: the caller asks it now and tells the answer with `card_is`.
    pub fn begin_card_question(&self) -> bool { self.files.is_some() && !std::mem::replace(&mut self.known.lock().unwrap().card_asked, true) }
    /// None: the driver did not answer, and the next start of recognition asks it again.
    pub fn card_is(&self, card: Option<Option<GraphicsCard>>) {
        let mut known = self.known.lock().unwrap();
        (known.card_asked, known.card) = (card.is_some(), card);
    }

    /// Turbo was asked for where the usual model is not here yet: that one comes first. False: it does not come after it.
    pub fn queue(&self, on: bool) { self.known.lock().unwrap().queued = on; }
    /// True: recognition works now, and it is the turn of Turbo.
    pub fn leaves_the_queue(&self) -> bool { std::mem::take(&mut self.known.lock().unwrap().queued) }
    /// The usual model was chosen where Turbo stood beside it, so the main window does not offer Turbo right after that.
    pub fn usual_is_chosen(&self, state: &AppState) {
        self.queue(false);
        if self.view(state).is_some_and(|view| view.allows(Action::Dismiss)) { self.dismiss(); }
    }

    /// A button was pressed. One that has left the screen meanwhile does nothing.
    pub fn press(&self, action: Action, state: &AppState) -> Next {
        let Some(view) = self.view(state).filter(|view| view.allows(action)) else { return Next::Nothing };
        match action {
            Action::Install | Action::DownloadAgain => return self.bring(state),
            // With Turbo here it means one more start.
            Action::Retry if !matches!(view.stage, Stage::Failed { .. }) => return self.bring(state),
            Action::Cancel => { self.cancel(); return Next::Cancel; }
            Action::Dismiss => { self.dismiss(); return Next::Nothing; }
            Action::Retry => self.retry(),
            Action::SwitchOn | Action::SwitchOff => self.switch(action == Action::SwitchOn),
            Action::Remove => self.ask_removal(),
        }
        Next::Restart
    }
    /// The card is checked on the usual model, and recognition works with it until Turbo has come: a missing one comes first.
    fn bring(&self, state: &AppState) -> Next {
        let Some(card) = state.recognition.as_ref().filter(|card| card.offers_download(true)) else { return Next::Download };
        self.queue(true);
        Next::UsualFirst { fresh: !card.offers_download(false) }
    }
    /// "Не сейчас" and "Понятно": from now on only the settings speak of it.
    fn dismiss(&self) {
        let mut known = self.known.lock().unwrap();
        (known.kept.dismissed, known.refused_now, known.download_failed) = (true, false, None);
        self.keep(&known.kept);
    }
    /// "Отменить": an earlier "no" is in force again.
    fn cancel(&self) {
        let mut known = self.known.lock().unwrap();
        known.kept.dismissed = known.declined;
        self.keep(&known.kept);
    }
    fn switch(&self, on: bool) {
        let mut known = self.known.lock().unwrap();
        (known.kept.off, known.failed, known.awaited) = (!on, None, on);
        self.keep(&known.kept);
        journal::write(Part::Whisper, if on { "Turbo включена" } else { "Turbo выключена" }, &[]);
    }
    /// One more try with the card.
    fn retry(&self) {
        let mut known = self.known.lock().unwrap();
        (known.failed, known.awaited) = (None, true);
    }

    /// An installation begins. A part known to be broken goes first, the rest does not come again.
    pub fn begin_install(&self) {
        let Some(files) = &self.files else { return };
        let mut known = self.known.lock().unwrap();
        // One that does not go now, and is not as long as it should be, is replaced at the end of the download.
        let _ = match known.failed { Some(Reason::LibraryBroken) => files.remove_libraries(), Some(Reason::ModelBroken) => files.remove_model(), _ => Ok(()) };
        known.saved = files.saved();
        known.doing = Some(Step::Loading { saved: known.saved, retrying: false });
        (known.queued, known.failed, known.download_failed) = (false, None, None);
        // Whoever asks for Turbo has changed their mind: a download that is cut short by the end of the app is offered again.
        known.declined = std::mem::take(&mut known.kept.dismissed);
        // Nothing of the new files may fall to an old removal.
        (known.kept.installed, known.kept.removing) = (false, false);
        self.keep(&known.kept);
    }
    /// The way in which the card has read the phrase already: it is not to be checked again.
    pub fn way(&self) -> Option<String> { self.known.lock().unwrap().kept.way.clone() }
    pub fn step(&self, step: Step) {
        let mut known = self.known.lock().unwrap();
        // Only the card itself takes its refusal back, neither "Отменить" nor a site that does not answer.
        if let Step::CardReads { way } = &step { (known.kept.way, known.kept.refused) = (Some(way.clone()), None); self.keep(&known.kept); }
        known.doing = Some(step);
    }
    pub fn ended(&self, end: End) {
        let mut known = self.known.lock().unwrap();
        known.doing = None;
        known.saved = self.files.as_ref().map_or(0, Files::saved);
        match end {
            End::Ready => (known.kept.installed, known.kept.off, known.awaited) = (true, false, true),
            End::Cancelled => {}
            End::Failed(failure) => known.download_failed = Some(failure.text()),
            End::Refused(reason) => (known.kept.refused, known.refused_now) = (Some(reason), true),
        }
        self.keep(&known.kept);
    }

    /// "Удалить": first recognition leaves the card, then `remove_if_asked` takes the files away.
    fn ask_removal(&self) {
        let mut known = self.known.lock().unwrap();
        (known.kept.off, known.kept.removing, known.failed) = (true, true, None);
        self.keep(&known.kept);
    }
    /// The caller has closed the worker that could hold the files.
    pub fn remove_if_asked(&self) {
        let Some(files) = &self.files else { return };
        let mut known = self.known.lock().unwrap();
        if !known.kept.removing { return; }
        let removed = files.remove_libraries().and(files.remove_model());
        // What did not go has one more chance before the next start of recognition.
        known.kept = Kept { dismissed: true, off: true, removing: removed.is_err(), ..Kept::default() };
        known.saved = files.saved();
        self.keep(&known.kept);
        match removed {
            Ok(()) => journal::write(Part::Whisper, "Turbo удалена", &[]),
            Err(error) => journal::write(Part::Whisper, "Turbo не удалена", &[(journal::RAW, error.to_string())]),
        }
    }
}

/// What there is to say about Turbo. The second word: it is worth a card in the main window.
fn stage(files: &Files, known: &Known, state: &AppState) -> Option<(Stage, bool)> {
    let (kept, saved, total) = (&known.kept, known.saved, files.total());
    match &known.doing {
        Some(Step::Loading { saved, retrying }) => return Some((Stage::Downloading { saved: *saved, total, retrying: *retrying }, true)),
        Some(Step::Checking) => return Some((Stage::Checking, true)),
        Some(Step::CheckingCard | Step::CardReads { .. }) => return Some((Stage::CheckingCard, true)),
        None if known.queued => return Some((Stage::Queued { saved, total }, false)),
        None => {}
    }
    if kept.installed && kept.off { return Some((Stage::Off, false)); }
    if kept.installed {
        return Some(if let Some(reason) = known.failed { (Stage::Failed { reason: reason.text().into(), again: matches!(reason, Reason::LibraryBroken | Reason::ModelBroken) }, true) }
            else if known.runs && !known.starting { (Stage::Working { name: known.card.iter().flatten().next().map(|card| card.name.clone()) }, false) }
            else if state.listening { (Stage::Waiting, false) }
            else if known.starting || known.awaited { (Stage::Starting, known.awaited) }
            else { (Stage::Resting, false) });
    }
    let Some(card) = known.card.as_ref()? else { return Some((Stage::NoCard, false)) };
    Some(if card.is_too_old() { (Stage::OldCard, false) }
        else if card.has_an_old_driver() { (Stage::OldDriver, false) }
        // This is about the last try, a refusal may be about an earlier one.
        else if let Some(reason) = &known.download_failed { (Stage::DownloadFailed { reason: reason.clone(), saved, total }, true) }
        else if let Some(reason) = kept.refused { (Stage::Refused { reason: reason.text().into() }, known.refused_now) }
        else { (Stage::Offer { saved, total, name: card.name.clone() }, !kept.dismissed) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Settings;
    use crate::recognition::{Card, Remedy};
    use crate::turbo_files::tests::{lay, tiny, Folder};
    use serde_json::json;
    use std::path::Path;

    /// The weakest card Turbo is meant for, with the oldest driver that will do.
    fn card() -> GraphicsCard { GraphicsCard { name: "NVIDIA GeForce GTX 1650".into(), memory: 4_294_770_688, capability: 75, cuda: 12_000 } }
    /// The app with recognition that works.
    fn app() -> AppState { let mut state = AppState::new(Settings::defaults(Path::new("C:/test"))); state.audio_ready = true; state }
    /// The app with recognition that does not work, and what its own card says.
    fn without_recognition(card: Option<Card>) -> AppState { let mut state = app(); (state.audio_ready, state.recognition) = (false, card); state }
    fn in_a_talk(mut state: AppState) -> AppState { state.listening = true; state }
    fn no_model() -> Card { Card::Offer { unopened: false, manual: false, saved: 0, total: 9 } }
    /// The app as it starts, with the few bytes of Turbo that lie in the folder. The driver sees the card.
    fn opened(folder: &Folder) -> Turbo { let turbo = Turbo::open(Some(tiny(folder))); turbo.card_is(Some(Some(card()))); turbo }
    /// Turbo was installed in an earlier run of the app.
    fn installed(folder: &Folder) -> Turbo { lay(folder); opened(folder).ended(End::Ready); opened(folder) }
    /// What the settings show and whether the main window shows it too.
    fn shown(turbo: &Turbo, state: &AppState) -> Option<(Stage, bool)> { turbo.view(state).map(|view| (view.stage, view.card)) }
    fn failed(reason: Reason) -> Option<(Stage, bool)> {
        let again = matches!(reason, Reason::LibraryBroken | Reason::ModelBroken);
        Some((Stage::Failed { reason: reason.text().into(), again }, true))
    }
    fn offered(saved: u64) -> Stage { Stage::Offer { saved, total: 150, name: "NVIDIA GeForce GTX 1650".into() } }
    fn offer(saved: u64, card: bool) -> Option<(Stage, bool)> { Some((offered(saved), card)) }

    /// What the worker was started with: the ways on the card, None on the processor, and the model.
    type Call = (Option<String>, String);
    const ON_THE_CARD: (Option<&str>, &str) = (Some("int8_float16,int8_float32"), "large-v3-turbo-fast");
    const ON_THE_PROCESSOR: (Option<&str>, &str) = (None, "small");
    fn calls(calls: &[Call]) -> Vec<(Option<&str>, &str)> { calls.iter().map(|(ways, model)| (ways.as_deref(), model.as_str())).collect() }
    fn warmed(model: &str, way: Option<&str>) -> WarmupResult {
        WarmupResult { load_seconds: 1.0, warmup_seconds: 1.0, model: model.into(), way: way.map(String::from) }
    }
    /// Starts recognition as the app does. On the card the worker ends with `trouble`, if there is any.
    fn start(turbo: &Turbo, trouble: Option<Cause>) -> (Result<(), Cause>, Vec<Call>) {
        let mut calls = Vec::new();
        let result = turbo.start(false, |graphics, model| {
            calls.push((graphics.map(|graphics| graphics.ways.clone()), model.to_owned()));
            match (graphics, &trouble) {
                (Some(_), Some(cause)) => Err(StartFailure { cause: cause.clone(), raw: "CUDA failed".into() }),
                (Some(graphics), None) => Ok(((), warmed("large-v3-turbo-fast", graphics.ways.split(',').next()))),
                (None, _) => Ok(((), warmed("small", None))),
            }
        });
        (result.map(drop).map_err(|failure| failure.cause), calls)
    }

    // Who is offered Turbo.

    #[test]
    fn a_card_that_fits_is_offered_turbo() {
        let folder = Folder::new();
        let turbo = Turbo::open(Some(Files::of(folder.0.clone())));
        assert_eq!(turbo.view(&app()), None, "the card has not been asked about yet");
        turbo.card_is(Some(Some(card())));
        let stage = Stage::Offer { saved: 0, total: 2_174_828_879, name: "NVIDIA GeForce GTX 1650".into() };
        assert_eq!(turbo.view(&app()), Some(View { stage, card: true, locked: false }));
    }
    #[test]
    fn an_old_card_or_driver_is_named_in_the_settings_alone() {
        let folder = Folder::new();
        let turbo = opened(&folder);
        for (other, stage) in [
            (GraphicsCard { capability: 61, ..card() }, Stage::OldCard),
            (GraphicsCard { memory: 3_221_225_472, ..card() }, Stage::OldCard),
            (GraphicsCard { cuda: 11_080, ..card() }, Stage::OldDriver),
            // A new driver would not help this card.
            (GraphicsCard { capability: 61, cuda: 11_080, ..card() }, Stage::OldCard),
        ] {
            turbo.card_is(Some(Some(other)));
            assert_eq!(shown(&turbo, &app()), Some((stage, false)));
        }
    }

    #[test]
    fn without_a_card_of_nvidia_the_settings_say_so() {
        let folder = Folder::new();
        let turbo = opened(&folder);
        turbo.card_is(Some(None));
        assert_eq!(shown(&turbo, &app()), Some((Stage::NoCard, false)));
        // In Linux there is no Turbo by a button.
        let linux = Turbo::open(None);
        linux.card_is(Some(Some(card())));
        assert_eq!(linux.view(&app()), None);
    }
    #[test]
    fn the_card_is_asked_about_once() {
        let folder = Folder::new();
        let turbo = Turbo::open(Some(tiny(&folder)));
        assert!(turbo.begin_card_question() && !turbo.begin_card_question());
        assert_eq!(turbo.view(&app()), None, "the driver has not answered yet");
        assert!(!Turbo::open(None).begin_card_question(), "Linux");
        // A driver that was too slow is no proof that there is no card: the next start of recognition asks again.
        turbo.card_is(None);
        assert_eq!(turbo.view(&app()), None);
        assert!(turbo.begin_card_question());
        turbo.card_is(Some(Some(card())));
        assert!(!turbo.begin_card_question());
    }

    // What the main window shows.

    #[test]
    fn the_main_window_has_one_card_and_none_during_listening() {
        let folder = Folder::new();
        let turbo = opened(&folder);
        let shown = |state: &AppState| turbo.view(state).map(|view| (view.card, view.locked));
        assert_eq!(shown(&in_a_talk(app())), Some((false, true)));
        assert_eq!(shown(&without_recognition(None)), Some((true, true)), "recognition starts anew");
        // The card about recognition itself comes first.
        assert_eq!(shown(&without_recognition(Some(Card::Starting))), Some((false, true)));
    }
    #[test]
    fn the_buttons_work_while_recognition_waits_for_the_person() {
        let folder = Folder::new();
        let failed = |remedy| Card::StartFailed { reason: "x".into(), remedy };
        let again = || failed(Some(Remedy::DownloadAgain));
        let lost = || Card::DownloadFailed { reason: "x".into(), saved: 0, total: 9 };
        let locked = |turbo: &Turbo, card: Card| turbo.view(&without_recognition(Some(card))).unwrap().locked;
        // Turbo needs a recognition that works or the usual model, which is brought first.
        let turbo = opened(&folder);
        for card in [no_model(), lost(), again()] { assert!(!locked(&turbo, card.clone()), "{card:?}"); }
        for card in [failed(None), failed(Some(Remedy::Journal))] { assert!(locked(&turbo, card.clone()), "{card:?}: Turbo would not work either"); }
        // One that is here may be switched on, whatever is wrong with the usual one.
        let turbo = installed(&folder);
        turbo.switch(false);
        for card in [no_model(), lost(), again(), failed(None)] { assert!(!locked(&turbo, card.clone()), "{card:?}"); }
        for card in [Card::Starting, Card::Checking, Card::Downloading { saved: 0, total: 9, retrying: false }] { assert!(locked(&turbo, card.clone()), "{card:?}"); }
        assert!(turbo.view(&in_a_talk(without_recognition(Some(no_model())))).unwrap().locked);
    }
    #[test]
    fn turbo_comes_after_the_usual_model() {
        let folder = Folder::new();
        let turbo = opened(&folder);
        assert_eq!(turbo.press(Action::Install, &without_recognition(Some(no_model()))), Next::UsualFirst { fresh: false });
        let loading = without_recognition(Some(Card::Downloading { saved: 0, total: 9, retrying: false }));
        assert_eq!(shown(&turbo, &loading), Some((Stage::Queued { saved: 0, total: 150 }, false)));
        // A download that broke off goes on with the same choice.
        let broken = without_recognition(Some(Card::DownloadFailed { reason: "x".into(), saved: 0, total: 9 }));
        assert_eq!(shown(&turbo, &broken), Some((Stage::Queued { saved: 0, total: 150 }, false)));
        assert!(turbo.leaves_the_queue() && !turbo.leaves_the_queue(), "it comes once");
        assert_eq!(shown(&turbo, &app()), offer(0, true));
        // "Отменить" on the way. And nothing of it outlives the app: a download begins with a press alone.
        turbo.queue(true);
        assert!(!opened(&folder).leaves_the_queue());
        turbo.queue(false);
        assert!(!turbo.leaves_the_queue());
        assert_eq!(shown(&turbo, &without_recognition(Some(no_model()))), offer(0, false));
    }
    #[test]
    fn the_usual_model_comes_first_wherever_it_is_missing_or_torn() {
        let folder = Folder::new();
        let lost = Card::DownloadFailed { reason: "x".into(), saved: 0, total: 9 };
        let torn = Card::StartFailed { reason: "x".into(), remedy: Some(Remedy::DownloadAgain) };
        for (card, fresh) in [(no_model(), false), (lost, false), (torn, true)] {
            // A new download, and one more try after a download that failed.
            for (action, before) in [(Action::Install, None), (Action::Retry, Some(Failure::Broken))] {
                let turbo = opened(&folder);
                if let Some(failure) = before { turbo.ended(End::Failed(failure)); }
                assert_eq!(turbo.press(action, &without_recognition(Some(card.clone()))), Next::UsualFirst { fresh }, "{card:?}");
                assert!(turbo.leaves_the_queue());
            }
        }
        let turbo = opened(&folder);
        assert_eq!(turbo.press(Action::Install, &app()), Next::Download, "recognition works already");
        assert!(!turbo.leaves_the_queue());
    }
    #[test]
    fn whoever_chooses_the_usual_model_is_not_offered_turbo_at_once() {
        let folder = Folder::new();
        let state = without_recognition(Some(no_model()));
        let turbo = opened(&folder);
        turbo.queue(true);
        turbo.usual_is_chosen(&state);
        assert!(!turbo.leaves_the_queue());
        for turbo in [turbo, opened(&folder)] { assert_eq!(shown(&turbo, &app()), offer(0, false), "the settings still have it"); }
        // There was no choice yet: a new driver or a new card brings the offer.
        let folder = Folder::new();
        for other in [None, Some(GraphicsCard { cuda: 11_080, ..card() })] {
            let turbo = opened(&folder);
            turbo.card_is(Some(other));
            turbo.usual_is_chosen(&state);
            assert_eq!(shown(&opened(&folder), &app()), offer(0, true));
        }
        // Turbo that is here stays as it is.
        let turbo = installed(&folder);
        turbo.usual_is_chosen(&state);
        assert_eq!(calls(&start(&turbo, None).1), [ON_THE_CARD]);
    }
    #[test]
    fn what_was_dismissed_stays_in_the_settings_alone() {
        let folder = Folder::new();
        let state = app();
        let turbo = opened(&folder);
        turbo.dismiss();
        assert_eq!(shown(&turbo, &state), offer(0, false));
        assert_eq!(shown(&opened(&folder), &state), offer(0, false), "also after the app was closed");
        // A download that was asked for in the settings shows in the main window again.
        turbo.begin_install();
        assert_eq!(shown(&turbo, &state), Some((Stage::Downloading { saved: 0, total: 150, retrying: false }, true)));
        turbo.ended(End::Failed(Failure::Broken));
        assert_eq!(shown(&turbo, &state), Some((Stage::DownloadFailed { reason: "Связь прервалась.".into(), saved: 0, total: 150 }, true)));
        turbo.dismiss();
        assert_eq!(shown(&turbo, &state), offer(0, false));
    }
    #[test]
    fn a_refusal_shows_until_it_is_read_or_the_app_closes() {
        let folder = Folder::new();
        let state = app();
        let refused = |card| Some((Stage::Refused { reason: "Эта видеокарта расшифровала проверочную запись с ошибками.".into() }, card));
        let turbo = opened(&folder);
        turbo.begin_install();
        turbo.ended(End::Refused(Reason::WrongText));
        assert_eq!(shown(&turbo, &state), refused(true));
        assert_eq!(shown(&opened(&folder), &state), refused(false));
        turbo.dismiss();
        assert_eq!(shown(&turbo, &state), refused(false));
    }
    #[test]
    fn a_refusal_stands_until_the_card_reads_the_phrase() {
        let folder = Folder::new();
        let state = app();
        let refused = |card| Some((Stage::Refused { reason: "Эта видеокарта расшифровала проверочную запись с ошибками.".into() }, card));
        let turbo = opened(&folder);
        turbo.begin_install();
        turbo.ended(End::Refused(Reason::WrongText));
        // One more try and "Отменить": all is as it was, and nothing is offered.
        turbo.begin_install();
        assert_eq!(turbo.press(Action::Cancel, &state), Next::Cancel);
        turbo.ended(End::Cancelled);
        assert_eq!(shown(&turbo, &state), refused(true));
        assert_eq!(shown(&opened(&folder), &state), refused(false));
        // A download that fails says why first.
        turbo.begin_install();
        turbo.ended(End::Failed(Failure::Broken));
        assert!(matches!(shown(&turbo, &state), Some((Stage::DownloadFailed { .. }, true))));
        turbo.dismiss();
        assert_eq!(shown(&turbo, &state), refused(false));
        // The card has read the phrase, and the app closes before the model has come.
        turbo.begin_install();
        turbo.step(Step::CardReads { way: "int8_float16".into() });
        assert_eq!(shown(&opened(&folder), &state), offer(0, true), "also when the computer goes off");
        turbo.ended(End::Cancelled);
        for turbo in [turbo, opened(&folder)] { assert_eq!(shown(&turbo, &state), offer(0, true)); }
    }
    #[test]
    fn a_download_asked_for_after_a_no_is_not_forgotten_when_the_app_closes() {
        let folder = Folder::new();
        let state = app();
        let turbo = opened(&folder);
        turbo.dismiss();
        turbo.begin_install();
        folder.put("nvidia-12.9.2.10.wheel.part/package.whl", &[7; 60]);
        // The app closes: the download ends without a word from the person.
        turbo.ended(End::Cancelled);
        assert_eq!(shown(&opened(&folder), &state), offer(60, true));
        // "Отменить" is such a word: all is as before the download.
        let turbo = opened(&folder);
        turbo.dismiss();
        turbo.begin_install();
        assert_eq!(turbo.press(Action::Cancel, &state), Next::Cancel);
        turbo.ended(End::Cancelled);
        assert_eq!(shown(&turbo, &state), offer(60, false));
        assert_eq!(shown(&opened(&folder), &state), offer(60, false));
    }
    #[test]
    fn the_card_follows_the_steps() {
        let folder = Folder::new();
        let state = app();
        let turbo = opened(&folder);
        turbo.begin_install();
        for (step, stage) in [
            (Step::Loading { saved: 60, retrying: false }, Stage::Downloading { saved: 60, total: 150, retrying: false }),
            (Step::Loading { saved: 60, retrying: true }, Stage::Downloading { saved: 60, total: 150, retrying: true }),
            (Step::Checking, Stage::Checking),
            (Step::CheckingCard, Stage::CheckingCard),
        ] {
            turbo.step(step);
            assert_eq!(shown(&turbo, &state), Some((stage, true)));
        }
        folder.put("nvidia-12.9.2.10.wheel.part/package.whl", &[7; 60]);
        turbo.ended(End::Cancelled);
        assert_eq!(shown(&turbo, &state), offer(60, true), "what has come stays");
        assert_eq!(shown(&opened(&folder), &state), offer(60, true));
        lay(&folder);
        turbo.begin_install();
        turbo.ended(End::Ready);
        assert_eq!(shown(&turbo, &state), Some((Stage::Starting, true)));
        assert_eq!(shown(&turbo, &in_a_talk(app())), Some((Stage::Waiting, false)));
    }
    #[test]
    fn a_way_of_the_card_outlives_a_download_that_was_cancelled() {
        let folder = Folder::new();
        let turbo = opened(&folder);
        assert_eq!(turbo.way(), None);
        turbo.begin_install();
        turbo.step(Step::CardReads { way: "int8_float32".into() });
        turbo.ended(End::Cancelled);
        assert_eq!((turbo.way().as_deref(), opened(&folder).way().as_deref()), (Some("int8_float32"), Some("int8_float32")));
    }

    // How recognition starts.

    #[test]
    fn turbo_starts_on_the_card_with_the_libraries_of_the_app() {
        let folder = Folder::new();
        let turbo = installed(&folder);
        let state = app();
        assert!(turbo.needs_a_restart());
        let result = turbo.start(false, |graphics, model| {
            let graphics = graphics.unwrap();
            assert_eq!((&graphics.folder, graphics.ways.as_str(), model), (&folder.0.join("nvidia-12.9.2.10"), "int8_float16,int8_float32", "large-v3-turbo-fast"));
            assert_eq!(shown(&turbo, &state), Some((Stage::Starting, false)), "nobody has asked for it just now");
            Ok(((), warmed("large-v3-turbo-fast", Some("int8_float16"))))
        });
        assert_eq!(result.unwrap().1.model, "large-v3-turbo-fast");
        assert_eq!(shown(&turbo, &state), Some((Stage::Working { name: Some("NVIDIA GeForce GTX 1650".into()) }, false)));
        assert!(!turbo.needs_a_restart());
    }
    #[test]
    fn a_start_nobody_waits_for_shows_in_the_settings_alone() {
        let folder = Folder::new();
        let turbo = installed(&folder);
        // The person has asked for this start, and its card goes with it.
        turbo.retry();
        start(&turbo, None).0.unwrap();
        // The next one comes after a talk in which the worker fell, say.
        turbo.start(false, |_, _| {
            assert_eq!(shown(&turbo, &app()), Some((Stage::Starting, false)));
            Ok(((), warmed("large-v3-turbo-fast", Some("int8_float16"))))
        }).unwrap();
        assert!(matches!(shown(&turbo, &app()), Some((Stage::Working { .. }, false))));
    }
    #[test]
    fn the_way_that_worked_goes_first_the_next_time() {
        let folder = Folder::new();
        let turbo = installed(&folder);
        turbo.start(false, |_, _| Ok(((), warmed("large-v3-turbo-fast", Some("int8_float32"))))).unwrap();
        for turbo in [turbo, opened(&folder)] { assert_eq!(calls(&start(&turbo, None).1), [(Some("int8_float32,int8_float16"), "large-v3-turbo-fast")]); }
    }
    #[test]
    fn a_card_that_lets_down_leaves_recognition_to_the_processor() {
        let folder = Folder::new();
        let turbo = installed(&folder);
        let state = app();
        let (result, started) = start(&turbo, Some(Cause::CardMemory));
        assert_eq!((result, calls(&started)), (Ok(()), vec![ON_THE_CARD, ON_THE_PROCESSOR]));
        assert_eq!(shown(&turbo, &state), failed(Reason::CardMemory));
        assert!(!turbo.needs_a_restart());
        assert_eq!(calls(&start(&turbo, None).1), [ON_THE_PROCESSOR], "not until the person asks for it");
        turbo.retry();
        assert_eq!(shown(&turbo, &state), Some((Stage::Starting, true)));
        assert!(turbo.needs_a_restart());
        for turbo in [turbo, opened(&folder)] { assert_eq!(calls(&start(&turbo, None).1), [ON_THE_CARD]); }
    }
    #[test]
    fn what_is_not_the_fault_of_the_card_is_told_as_it_is() {
        let folder = Folder::new();
        for cause in [Cause::NoPackage, Cause::NoLibrary, Cause::NoPython, Cause::NoWorker, Cause::NotStarted, Cause::DiedAtOnce] {
            let turbo = installed(&folder);
            let (result, started) = start(&turbo, Some(cause.clone()));
            assert_eq!((result, calls(&started)), (Err(cause), vec![ON_THE_CARD]));
            // The next start tries the card again, and until then the settings say that Turbo is here.
            assert_eq!(shown(&turbo, &app()), Some((Stage::Resting, false)));
            assert_eq!(calls(&start(&turbo, None).1), [ON_THE_CARD]);
        }
    }
    #[test]
    fn lost_files_are_found_before_the_start() {
        for (lost, reason) in [("nvidia-12.9.2.10/nvidia/cublas/bin/cublasLt64_12.dll", Reason::LibraryBroken), ("models/large-v3-turbo/model.bin", Reason::ModelBroken)] {
            let folder = Folder::new();
            let turbo = installed(&folder);
            folder.put(lost, b"short");
            assert!(turbo.lost_files().unwrap().raw.starts_with("файлов нет или они другой длины: "), "the journal says what is wrong with the folder");
            let (result, started) = start(&turbo, None);
            assert_eq!((result, calls(&started)), (Ok(()), vec![ON_THE_PROCESSOR]), "{lost}");
            assert_eq!(shown(&turbo, &app()), failed(reason));
            // Only the lost part comes again.
            turbo.begin_install();
            assert_eq!(shown(&turbo, &app()), Some((Stage::Downloading { saved: if reason == Reason::LibraryBroken { 50 } else { 100 }, total: 150, retrying: false }, true)));
            turbo.ended(End::Cancelled);
            assert!(matches!(shown(&turbo, &app()), Some((Stage::Offer { .. }, true))), "{lost}");
        }
    }
    #[test]
    fn a_part_that_does_not_open_comes_anew_though_its_size_is_right() {
        let broken = Cause::ModelBroken { own: true };
        for (cause, left, gone) in [(Cause::LibraryBroken, 50, "nvidia-12.9.2.10"), (broken, 100, "models/large-v3-turbo")] {
            let folder = Folder::new();
            let turbo = installed(&folder);
            start(&turbo, Some(cause)).0.unwrap();
            turbo.begin_install();
            assert_eq!(shown(&turbo, &app()), Some((Stage::Downloading { saved: left, total: 150, retrying: false }, true)));
            assert!(!folder.has(gone));
        }
    }
    #[test]
    fn a_worker_that_is_gone_in_the_middle_of_listening_lets_turbo_down() {
        let folder = Folder::new();
        for (why, reason) in [(None, Reason::NoAnswer), (Some(Cause::CardMemory), Reason::CardMemory), (Some(Cause::DiedAtOnce), Reason::NoAnswer)] {
            let turbo = installed(&folder);
            turbo.let_down(why.clone().map(|cause| StartFailure { cause, raw: "CUDA failed".into() }).as_ref());
            assert_ne!(shown(&turbo, &app()), failed(reason), "Turbo did not run yet");
            start(&turbo, None).0.unwrap();
            turbo.let_down(why.map(|cause| StartFailure { cause, raw: "CUDA failed".into() }).as_ref());
            assert_eq!(shown(&turbo, &app()), failed(reason));
            assert!(!turbo.needs_a_restart(), "nothing runs on the card any more");
            assert_eq!(calls(&start(&turbo, None).1), [ON_THE_PROCESSOR]);
        }
    }

    #[test]
    fn without_the_usual_model_turbo_can_be_mended_and_switched_on() {
        let folder = Folder::new();
        let turbo = installed(&folder);
        let state = without_recognition(Some(no_model()));
        // Somebody has removed the usual model, and the card lets Turbo down.
        let both = turbo.start(false, |graphics, _| Err::<((), _), _>(StartFailure { cause: if graphics.is_some() { Cause::CardMemory } else { Cause::NoModel }, raw: "x".into() }));
        assert_eq!(both.unwrap_err().cause, Cause::NoModel, "the card of recognition offers the usual one");
        assert_eq!(shown(&turbo, &state), Some((Stage::Failed { reason: Reason::CardMemory.text().into(), again: false }, false)));
        assert_eq!(turbo.press(Action::Retry, &state), Next::Restart);
        assert!(turbo.needs_a_restart());
        turbo.switch(false);
        assert_eq!((shown(&turbo, &state), turbo.press(Action::SwitchOn, &state)), (Some((Stage::Off, false)), Next::Restart));
        assert!(turbo.needs_a_restart());
        assert_eq!(calls(&start(&turbo, None).1), [ON_THE_CARD]);
    }

    #[test]
    fn a_talk_without_the_usual_model_goes_on_with_turbo_on_the_processor() {
        let folder = Folder::new();
        let turbo = installed(&folder);
        start(&turbo, None).0.unwrap();
        turbo.let_down(None);
        let go_on = |in_a_talk: bool, trouble: Cause| {
            let mut started = Vec::new();
            let result = turbo.start(in_a_talk, |graphics, model| {
                started.push((graphics.map(|graphics| graphics.ways.clone()), model.to_owned()));
                if model == OWN_MODEL { Err(StartFailure { cause: trouble.clone(), raw: "x".into() }) } else { Ok(((), warmed(model, None))) }
            });
            (result.map(drop).map_err(|failure| failure.cause), started)
        };
        let (result, started) = go_on(true, Cause::NoModel);
        assert_eq!((result, calls(&started)), (Ok(()), vec![ON_THE_PROCESSOR, (None, "large-v3-turbo-fast")]));
        // It is slow. The end of the talk starts recognition anew, and then a card offers the usual model.
        assert!(turbo.needs_a_restart());
        let (result, started) = go_on(false, Cause::NoModel);
        assert_eq!((result, calls(&started)), (Err(Cause::NoModel), vec![ON_THE_PROCESSOR]));
        assert!(!turbo.needs_a_restart());
        // A torn one is no better than none.
        assert_eq!(calls(&go_on(true, Cause::ModelBroken { own: true }).1), [ON_THE_PROCESSOR, (None, "large-v3-turbo-fast")]);
        // What stopped the usual model for another reason would stop Turbo too.
        assert_eq!(calls(&go_on(true, Cause::NoMemory).1), [ON_THE_PROCESSOR]);
        folder.put("models/large-v3-turbo/model.bin", b"short");
        assert_eq!(calls(&go_on(true, Cause::NoModel).1), [ON_THE_PROCESSOR], "a torn Turbo is no help");
    }

    // Off, on and away.

    #[test]
    fn turbo_goes_off_and_on() {
        let folder = Folder::new();
        let turbo = installed(&folder);
        let state = app();
        start(&turbo, None).0.unwrap();
        turbo.switch(false);
        assert!(turbo.needs_a_restart(), "the worker still holds the card");
        assert_eq!(calls(&start(&turbo, None).1), [ON_THE_PROCESSOR]);
        assert!(!turbo.needs_a_restart());
        for turbo in [&turbo, &opened(&folder)] { assert_eq!(shown(turbo, &state), Some((Stage::Off, false))); }
        turbo.switch(true);
        assert_eq!(shown(&turbo, &state), Some((Stage::Starting, true)));
        assert_eq!(calls(&start(&turbo, None).1), [ON_THE_CARD]);
        // Off and on again is one more try after a failure too.
        turbo.let_down(None);
        turbo.switch(false);
        turbo.switch(true);
        assert_eq!(calls(&start(&turbo, None).1), [ON_THE_CARD]);
    }
    #[test]
    fn a_removed_turbo_is_gone_and_does_not_come_back_by_itself() {
        let folder = Folder::new();
        let turbo = installed(&folder);
        let state = app();
        folder.put("models/small/model.bin", b"small");
        start(&turbo, None).0.unwrap();
        turbo.ask_removal();
        assert_eq!(shown(&turbo, &state), Some((Stage::Off, false)));
        assert!(turbo.needs_a_restart() && folder.has("models/large-v3-turbo"), "the worker holds the files until it is closed");
        turbo.remove_if_asked();
        assert_eq!((folder.names(""), folder.names("models")), (vec!["models".to_string(), "turbo.json".into()], vec!["small".to_string()]));
        assert_eq!(calls(&start(&turbo, None).1), [ON_THE_PROCESSOR]);
        for turbo in [&turbo, &opened(&folder)] { assert_eq!(shown(turbo, &state), offer(0, false)); }
        // Installed once more, it works at once.
        turbo.begin_install();
        lay(&folder);
        turbo.ended(End::Ready);
        turbo.remove_if_asked();
        assert_eq!(calls(&start(&turbo, None).1), [ON_THE_CARD]);
    }
    #[test]
    fn a_removal_cut_short_goes_on_in_the_next_run() {
        let folder = Folder::new();
        installed(&folder).ask_removal();
        let turbo = opened(&folder);
        assert_eq!(shown(&turbo, &app()), Some((Stage::Off, false)));
        turbo.remove_if_asked();
        assert_eq!(folder.names(""), ["models", "turbo.json"]);
        assert_eq!(shown(&turbo, &app()), offer(0, false));
        // Files that come after the removal was asked for are not its files.
        turbo.ask_removal();
        turbo.begin_install();
        lay(&folder);
        turbo.ended(End::Ready);
        turbo.remove_if_asked();
        assert!(folder.has("nvidia-12.9.2.10") && folder.has("models/large-v3-turbo"));
    }
    #[cfg(windows)]
    #[test]
    fn a_file_that_does_not_go_is_removed_another_time() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = Folder::new();
        let turbo = installed(&folder);
        turbo.ask_removal();
        // Others may read the file, but not delete it.
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(folder.0.join("models/large-v3-turbo/model.bin")).unwrap();
        turbo.remove_if_asked();
        assert!(folder.has("models/large-v3-turbo/model.bin") && !folder.has("nvidia-12.9.2.10"));
        assert_eq!(calls(&start(&turbo, None).1), [ON_THE_PROCESSOR]);
        drop(held);
        turbo.remove_if_asked();
        assert_eq!(folder.names("models"), [""; 0]);
    }

    // What outlives the app.

    #[test]
    fn a_file_that_cannot_be_read_counts_as_none() {
        let folder = Folder::new();
        for text in ["", "{", "[]", "{\"installed\": 7}"] {
            folder.put("turbo.json", text.as_bytes());
            assert_eq!(shown(&opened(&folder), &app()), offer(0, true), "{text}");
        }
        // A later version of the app may write more than this one knows.
        folder.put("turbo.json", br#"{"refused": "too_hot", "dismissed": true, "colour": "green"}"#);
        assert_eq!(shown(&opened(&folder), &app()), Some((Stage::Refused { reason: Reason::NoAnswer.text().into() }, false)));
    }
    #[test]
    fn a_choice_that_cannot_be_written_down_acts_until_the_app_closes() {
        let folder = Folder::new();
        // A folder stands where the file should be.
        folder.put("turbo.json/x", b"");
        let turbo = opened(&folder);
        turbo.dismiss();
        assert_eq!(shown(&turbo, &app()), offer(0, false));
        assert_eq!(shown(&opened(&folder), &app()), offer(0, true));
    }

    // Words and buttons.

    #[test]
    fn every_reason_has_the_words_of_the_design() {
        for (cause, text) in [
            (Cause::NoCard, "Windows сейчас не видит видеокарту NVIDIA."),
            (Cause::CardMemory, "Не хватило памяти видеокарты. Закрой игры и другие программы, которые её занимают."),
            (Cause::WrongText, "Эта видеокарта расшифровала проверочную запись с ошибками."),
            (Cause::LibraryBroken, "Файлы Turbo повреждены."),
            (Cause::ModelBroken { own: true }, "Файлы Turbo повреждены."),
            (Cause::NoModel, "Файлы Turbo повреждены."),
            (Cause::NoMemory, "Не хватило памяти, чтобы загрузить модель. Закрой лишние программы."),
            (Cause::NoAnswer, "Видеокарта не ответила. Подробности записаны в журнал."),
            (Cause::Other, "Видеокарта не ответила. Подробности записаны в журнал."),
        ] {
            assert_eq!(Reason::of(&cause).map(Reason::text), Some(text), "{cause:?}");
        }
        assert_eq!(Reason::of(&Cause::NoDevices), None);
    }
    #[test]
    fn only_the_buttons_on_the_screen_do_something() {
        use Action::*;
        let all = [Install, DownloadAgain, Cancel, Dismiss, Retry, SwitchOn, SwitchOff, Remove];
        let failed = |again| Stage::Failed { reason: "x".into(), again };
        let cases: [(Stage, &[Action]); 16] = [
            (offered(0), &[Install, Dismiss]),
            (Stage::Queued { saved: 0, total: 2 }, &[]),
            (Stage::Downloading { saved: 0, total: 2, retrying: false }, &[Cancel]),
            (Stage::Checking, &[]), (Stage::CheckingCard, &[]), (Stage::Waiting, &[]), (Stage::Starting, &[]),
            (Stage::DownloadFailed { reason: "x".into(), saved: 0, total: 2 }, &[Dismiss, Retry]),
            (Stage::Refused { reason: "x".into() }, &[Dismiss, Retry]),
            (Stage::Working { name: None }, &[SwitchOff, Remove]),
            (Stage::Off, &[SwitchOn, Remove]),
            (failed(false), &[Retry, SwitchOff, Remove]),
            (failed(true), &[DownloadAgain, SwitchOff, Remove]),
            (Stage::NoCard, &[]), (Stage::OldDriver, &[]), (Stage::OldCard, &[]),
        ];
        for (stage, buttons) in cases {
            let view = |locked| View { stage: stage.clone(), card: true, locked };
            assert_eq!(all.into_iter().filter(|action| view(false).allows(*action)).collect::<Vec<_>>(), buttons, "{stage:?}");
            // During listening a download may be stopped, nothing else.
            assert_eq!(all.into_iter().filter(|action| view(true).allows(*action)).collect::<Vec<_>>(), if buttons == [Cancel] { buttons } else { &[] }, "{stage:?}");
        }
    }
    #[test]
    fn a_press_does_what_the_button_says_and_leaves_the_rest_to_the_app() {
        use Action::*;
        let folder = Folder::new();
        let state = app();
        let turbo = opened(&folder);
        for action in [DownloadAgain, Cancel, Retry, SwitchOn, SwitchOff, Remove] {
            assert_eq!(turbo.press(action, &state), Next::Nothing, "{action:?} is not on the screen");
        }
        assert_eq!((shown(&turbo, &state), folder.has("turbo.json")), (offer(0, true), false));
        assert_eq!(turbo.press(Install, &state), Next::Download);
        turbo.begin_install();
        assert_eq!((turbo.press(Install, &state), turbo.press(Cancel, &state)), (Next::Nothing, Next::Cancel));
        // "Повторить" goes on with the download, whether it broke off or the card was refused.
        for end in [End::Failed(Failure::Broken), End::Refused(Reason::NoCard)] {
            turbo.ended(end);
            assert_eq!(turbo.press(Retry, &state), Next::Download);
        }
        assert_eq!(turbo.press(Dismiss, &state), Next::Nothing);
        assert!(matches!(shown(&turbo, &state), Some((Stage::Refused { .. }, false))));

        let turbo = installed(&folder);
        start(&turbo, None).0.unwrap();
        assert_eq!(turbo.press(SwitchOff, &in_a_talk(app())), Next::Nothing, "the talk comes first");
        assert_eq!((turbo.press(SwitchOff, &state), shown(&turbo, &state)), (Next::Restart, Some((Stage::Off, false))));
        start(&turbo, None).0.unwrap();
        assert_eq!((turbo.press(SwitchOn, &state), shown(&turbo, &state)), (Next::Restart, Some((Stage::Starting, true))));
        start(&turbo, Some(Cause::CardMemory)).0.unwrap();
        // With Turbo here "Повторить" is one more start.
        assert_eq!((turbo.press(Retry, &state), shown(&turbo, &state)), (Next::Restart, Some((Stage::Starting, true))));
        start(&turbo, Some(Cause::LibraryBroken)).0.unwrap();
        assert_eq!(turbo.press(DownloadAgain, &state), Next::Download);
        assert_eq!((turbo.press(Remove, &state), shown(&turbo, &state)), (Next::Restart, Some((Stage::Off, false))));
        turbo.remove_if_asked();
        assert_eq!(shown(&turbo, &state), offer(0, false));
    }
    #[test]
    fn the_window_reads_the_stage_and_names_the_action() {
        let said = |stage: Stage| serde_json::to_value(View { stage, card: true, locked: false }).unwrap();
        for (stage, expected) in [
            (Stage::Downloading { saved: 1, total: 2, retrying: true }, json!({"stage": "downloading", "saved": 1, "total": 2, "retrying": true, "card": true, "locked": false})),
            (Stage::CheckingCard, json!({"stage": "checkingCard", "card": true, "locked": false})),
            (Stage::Working { name: Some("x".into()) }, json!({"stage": "working", "name": "x", "card": true, "locked": false})),
            (offered(0), json!({"stage": "offer", "saved": 0, "total": 150, "name": "NVIDIA GeForce GTX 1650", "card": true, "locked": false})),
            (Stage::Queued { saved: 1, total: 2 }, json!({"stage": "queued", "saved": 1, "total": 2, "card": true, "locked": false})),
            (Stage::NoCard, json!({"stage": "noCard", "card": true, "locked": false})),
            (Stage::Failed { reason: "x".into(), again: true }, json!({"stage": "failed", "reason": "x", "again": true, "card": true, "locked": false})),
        ] { assert_eq!(said(stage), expected); }
        for (word, action) in [("install", Action::Install), ("downloadAgain", Action::DownloadAgain), ("cancel", Action::Cancel), ("dismiss", Action::Dismiss),
            ("retry", Action::Retry), ("switchOn", Action::SwitchOn), ("switchOff", Action::SwitchOff), ("remove", Action::Remove)] {
            assert_eq!(serde_json::from_value::<Action>(json!(word)).unwrap(), action);
        }
    }
}
