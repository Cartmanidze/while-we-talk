//! Turbo on a graphics card of NVIDIA: what the person has chosen, what the app knows about it, and what the window shows.
//! It decides whether recognition starts on the card, and goes on without the card when the card lets it down.
use crate::core::{AppState, Settings};
use crate::graphics_card::GraphicsCard;
use crate::journal::{self, Part};
use crate::model_download::Failure;
use crate::recognition::{is_auto, Cause, StartFailure, AUTO};
use crate::transcription::WarmupResult;
use crate::turbo_files::Files;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::{fs, io};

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
            Cause::NoModel(_) | Cause::ModelBroken { .. } => Self::ModelBroken,
            Cause::NoMemory { .. } => Self::NoMemory,
            Cause::NoAnswer | Cause::Other => Self::NoAnswer,
            Cause::NoPython | Cause::NoWorker | Cause::NotStarted | Cause::DiedAtOnce | Cause::NoPackage(_) | Cause::NoLibrary | Cause::NoDevices => return None,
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
    Offer { saved: u64, total: u64 },
    Downloading { saved: u64, total: u64, retrying: bool },
    Checking, CheckingCard,
    DownloadFailed { reason: String, saved: u64, total: u64 },
    /// The card did not pass the check, so the model did not come.
    Refused { reason: String },
    /// Turbo starts as soon as listening ends.
    Waiting,
    Starting,
    /// `name`: of the card, once the driver has told it.
    Working { name: Option<String> },
    Off,
    /// Turbo is here, but the card let it down. `again`: its files are to be downloaded anew.
    Failed { reason: String, again: bool },
    /// The fields of the settings that hold Turbo off, by their names in the window.
    OtherSettings { fields: Vec<&'static str> },
    OldDriver, OldCard,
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
            Stage::Checking | Stage::CheckingCard | Stage::Waiting | Stage::Starting | Stage::OtherSettings { .. } | Stage::OldDriver | Stage::OldCard => &[],
        };
        buttons.contains(&action) && (!self.locked || action == Cancel)
    }
}

/// What a press of a button leaves to the app.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Next {
    Nothing,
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
    /// Somebody has built the app with Turbo beside the worker.
    beside_worker: bool,
    known: Mutex<Known>,
}

#[derive(Default)]
struct Known {
    kept: Kept,
    /// How much of Turbo is on the disk. Counted when it changes: the view is asked for many times a second.
    saved: u64,
    card_asked: bool,
    card: Option<GraphicsCard>,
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
    runs: Runs,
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

/// The recognition that runs now.
#[derive(Default, PartialEq)]
enum Runs {
    #[default]
    Other,
    Turbo,
    /// A large model on the card with the libraries of the person: there is nothing better to offer.
    OwnLarge,
}

impl Known {
    /// The person has asked for Turbo: it is here or a part of it, on its way, switched off or removed, or the card was refused.
    fn asked_for(&self) -> bool {
        self.kept.installed || self.kept.off || self.kept.refused.is_some() || self.doing.is_some() || self.saved > 0
    }
    /// Turbo is here, and nothing speaks against it.
    fn wants_turbo(&self, settings: &Settings) -> bool {
        self.kept.installed && !self.kept.off && self.failed.is_none() && in_the_way(settings).is_empty()
    }
}

/// The names of Turbo in the settings.
fn names_turbo(model: &str) -> bool { ["large-v3-turbo", "large-v3-turbo-fast"].iter().any(|name| model.trim().eq_ignore_ascii_case(name)) }

/// The fields of the settings that hold Turbo off, by their names in the window.
fn in_the_way(settings: &Settings) -> Vec<&'static str> {
    let fields = [("Модель распознавания", is_auto(&settings.whisper_model) || names_turbo(&settings.whisper_model)),
        ("Python для Whisper", is_auto(&settings.python_path)), ("Папка с библиотеками NVIDIA", is_auto(&settings.cuda_lib_path))];
    fields.into_iter().filter(|(_, fits)| !fits).map(|(name, _)| name).collect()
}

impl Turbo {
    pub fn open(files: Option<Files>, beside_worker: bool) -> Self {
        let mut known = Known::default();
        if let Some(files) = &files {
            // A file that cannot be read counts as none: Turbo is offered, and what is on the disk does not come again.
            known.kept = fs::read(files.whisper.join(KEPT)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
            known.saved = files.saved();
        }
        Self { files, beside_worker, known: Mutex::new(known) }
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
        let (stage, card) = self.stage(self.files.as_ref()?, &self.known.lock().unwrap(), state)?;
        // The card about recognition itself comes first, and during listening the window is for the talk.
        Some(View { stage, card: card && !state.listening && state.recognition.is_none(), locked: state.listening || !state.audio_ready })
    }
    /// The second word: it is worth a card in the main window.
    fn stage(&self, files: &Files, known: &Known, state: &AppState) -> Option<(Stage, bool)> {
        let (kept, saved, total) = (&known.kept, known.saved, files.total());
        match &known.doing {
            Some(Step::Loading { saved, retrying }) => return Some((Stage::Downloading { saved: *saved, total, retrying: *retrying }, true)),
            Some(Step::Checking) => return Some((Stage::Checking, true)),
            Some(Step::CheckingCard | Step::CardReads { .. }) => return Some((Stage::CheckingCard, true)),
            None => {}
        }
        if kept.installed && kept.off { return Some((Stage::Off, false)); }
        if known.runs == Runs::OwnLarge { return None; }
        let fields = in_the_way(&state.settings);
        if kept.installed {
            return Some(if !fields.is_empty() { (Stage::OtherSettings { fields }, false) }
                else if let Some(reason) = known.failed { (Stage::Failed { reason: reason.text().into(), again: matches!(reason, Reason::LibraryBroken | Reason::ModelBroken) }, true) }
                else if known.runs == Runs::Turbo && !known.starting { (Stage::Working { name: known.card.as_ref().map(|card| card.name.clone()) }, false) }
                else if state.listening { (Stage::Waiting, false) }
                else if known.starting || known.awaited { (Stage::Starting, known.awaited) }
                // Recognition itself does not work: its own card says why.
                else { return None; });
        }
        let card = known.card.as_ref().filter(|_| !self.beside_worker)?;
        Some(if card.is_too_old() { (Stage::OldCard, false) }
            else if card.has_an_old_driver() { (Stage::OldDriver, false) }
            else if !fields.is_empty() { (Stage::OtherSettings { fields }, false) }
            // This is about the last try, a refusal may be about an earlier one.
            else if let Some(reason) = &known.download_failed { (Stage::DownloadFailed { reason: reason.clone(), saved, total }, true) }
            else if let Some(reason) = kept.refused { (Stage::Refused { reason: reason.text().into() }, known.refused_now) }
            else { (Stage::Offer { saved, total }, !kept.dismissed) })
    }

    /// Starts recognition. `launch` starts the worker: on the card with the libraries of the app, or without them as the
    /// settings say. The model is its second word. When the card lets Turbo down, recognition starts without it at once.
    pub fn start<T>(&self, settings: &Settings, mut launch: impl FnMut(Option<&Graphics>, &str) -> Started<T>) -> Started<T> {
        if let Some(graphics) = self.begin(settings) {
            let result = self.lost_files().map_or_else(|| launch(Some(&graphics), AUTO), Err);
            match &result {
                Err(failure) if Reason::of(&failure.cause).is_some() => self.give_up(failure),
                _ => { self.came_to(&result, true); return result; }
            }
        }
        // Turbo of the button is for the card alone: the processor would lag behind the talk, and before the end of the
        // download or after a removal it is not here at all.
        let of_the_button = self.known.lock().unwrap().asked_for() && names_turbo(&settings.whisper_model) && in_the_way(settings).is_empty();
        let model = if of_the_button { AUTO } else { &settings.whisper_model };
        let result = launch(None, model);
        self.came_to(&result, false);
        result
    }
    /// None: this start is not for the card.
    fn begin(&self, settings: &Settings) -> Option<Graphics> {
        let files = self.files.as_ref()?;
        let mut known = self.known.lock().unwrap();
        if !known.wants_turbo(settings) { return None; }
        known.starting = true;
        Some(Graphics::of(files, known.kept.way.as_deref()))
    }
    /// The worker would name them too, but a library that is cut short may hang it.
    fn lost_files(&self) -> Option<StartFailure> {
        let files = self.files.as_ref()?;
        let cause = if !files.libraries_ready() { Cause::LibraryBroken }
            else if !files.model_ready() { Cause::ModelBroken { model: files.model.name.clone(), own: true } }
            else { return None; };
        Some(StartFailure { cause, raw: format!("файлов нет или они другой длины: {}", files.whisper.display()) })
    }
    fn came_to<T>(&self, result: &Started<T>, on_turbo: bool) {
        let mut known = self.known.lock().unwrap();
        known.runs = match result {
            Ok(_) if on_turbo => Runs::Turbo,
            Ok((_, warmup)) if warmup.graphics_card && (names_turbo(&warmup.model) || warmup.model == "large-v3") => Runs::OwnLarge,
            _ => Runs::Other,
        };
        if !on_turbo { return; }
        (known.starting, known.awaited) = (false, false);
        if let Ok((_, WarmupResult { way: Some(way), .. })) = result {
            if known.kept.way.as_ref() != Some(way) { known.kept.way = Some(way.clone()); self.keep(&known.kept); }
        }
    }
    /// The card is not tried again until the person asks for it or the app opens anew.
    fn give_up(&self, failure: &StartFailure) {
        let mut known = self.known.lock().unwrap();
        known.failed = Some(Reason::of(&failure.cause).unwrap_or(Reason::NoAnswer));
        (known.starting, known.awaited, known.runs) = (false, false, Runs::Other);
        journal::write(Part::Whisper, "переход на процессор", &[("причина", failure.cause.code().to_owned()), (journal::RAW, failure.raw.clone())]);
    }
    /// The worker is gone in the middle of listening. Nothing changes when it was not Turbo. `why`: what is known of the cause.
    pub fn let_down(&self, why: Option<&StartFailure>) {
        if self.known.lock().unwrap().runs != Runs::Turbo { return; }
        match why { Some(failure) => self.give_up(failure), None => self.give_up(&StartFailure { cause: Cause::NoAnswer, raw: String::new() }) }
    }
    /// The worker that runs now is not the one that should: Turbo is ready and does not run, or runs and should not.
    pub fn needs_a_restart(&self, settings: &Settings) -> bool {
        let known = self.known.lock().unwrap();
        known.wants_turbo(settings) != (known.runs == Runs::Turbo)
    }

    /// True once in a run of the app: the caller asks the driver now and tells the answer with `card_is`.
    pub fn begin_card_question(&self) -> bool { self.files.is_some() && !std::mem::replace(&mut self.known.lock().unwrap().card_asked, true) }
    pub fn card_is(&self, card: Option<GraphicsCard>) { self.known.lock().unwrap().card = card; }

    /// A button was pressed. One that has left the screen meanwhile does nothing.
    pub fn press(&self, action: Action, state: &AppState) -> Next {
        let Some(view) = self.view(state).filter(|view| view.allows(action)) else { return Next::Nothing };
        match action {
            Action::Install | Action::DownloadAgain => return Next::Download,
            // With Turbo here it means one more start.
            Action::Retry if !matches!(view.stage, Stage::Failed { .. }) => return Next::Download,
            Action::Cancel => { self.cancel(); return Next::Cancel; }
            Action::Dismiss => { self.dismiss(); return Next::Nothing; }
            Action::Retry => self.retry(),
            Action::SwitchOn | Action::SwitchOff => self.switch(action == Action::SwitchOn),
            Action::Remove => self.ask_removal(),
        }
        Next::Restart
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
        (known.failed, known.download_failed) = (None, None);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::turbo_files::tests::{lay, tiny, Folder};
    use serde_json::json;
    use std::path::Path;

    /// The weakest card Turbo is meant for, with the oldest driver that will do.
    fn card() -> GraphicsCard { GraphicsCard { name: "NVIDIA GeForce GTX 1650".into(), memory: 4_294_770_688, capability: 75, cuda: 12_000 } }
    /// `auto` in the three fields.
    fn settings() -> Settings {
        let mut settings = Settings::defaults(Path::new("C:/test"));
        (settings.whisper_model, settings.python_path, settings.cuda_lib_path) = ("auto".into(), "auto".into(), "auto".into());
        settings
    }
    fn with_model(model: &str) -> Settings { Settings { whisper_model: model.into(), ..settings() } }
    /// The app with recognition that works.
    fn app(settings: Settings) -> AppState { let mut state = AppState::new(settings); state.audio_ready = true; state }
    /// The app as it starts, with the few bytes of Turbo that lie in the folder. The driver sees the card.
    fn opened(folder: &Folder) -> Turbo { let turbo = Turbo::open(Some(tiny(folder)), false); turbo.card_is(Some(card())); turbo }
    /// Turbo was installed in an earlier run of the app.
    fn installed(folder: &Folder) -> Turbo { lay(folder); opened(folder).ended(End::Ready); opened(folder) }
    /// What the settings show and whether the main window shows it too.
    fn shown(turbo: &Turbo, state: &AppState) -> Option<(Stage, bool)> { turbo.view(state).map(|view| (view.stage, view.card)) }
    fn failed(reason: Reason) -> Option<(Stage, bool)> {
        let again = matches!(reason, Reason::LibraryBroken | Reason::ModelBroken);
        Some((Stage::Failed { reason: reason.text().into(), again }, true))
    }
    fn offer(saved: u64, card: bool) -> Option<(Stage, bool)> { Some((Stage::Offer { saved, total: 150 }, card)) }

    /// What the worker was started with: the ways on the card, None on the processor, and the model.
    type Call = (Option<String>, String);
    const ON_THE_CARD: (Option<&str>, &str) = (Some("int8_float16,int8_float32"), "auto");
    fn calls(calls: &[Call]) -> Vec<(Option<&str>, &str)> { calls.iter().map(|(ways, model)| (ways.as_deref(), model.as_str())).collect() }
    fn warmed(model: &str, graphics_card: bool, way: Option<&str>) -> WarmupResult {
        WarmupResult { load_seconds: 1.0, warmup_seconds: 1.0, model: model.into(), way: way.map(String::from), graphics_card }
    }
    /// Starts recognition as the app does. On the card the worker ends with `trouble`, if there is any.
    fn start(turbo: &Turbo, settings: &Settings, trouble: Option<Cause>) -> (Result<(), Cause>, Vec<Call>) {
        let mut calls = Vec::new();
        let result = turbo.start(settings, |graphics, model| {
            calls.push((graphics.map(|graphics| graphics.ways.clone()), model.to_owned()));
            match (graphics, &trouble) {
                (Some(_), Some(cause)) => Err(StartFailure { cause: cause.clone(), raw: "CUDA failed".into() }),
                (Some(graphics), None) => Ok(((), warmed("large-v3-turbo-fast", true, graphics.ways.split(',').next()))),
                (None, _) => Ok(((), warmed("small", false, None))),
            }
        });
        (result.map(drop).map_err(|failure| failure.cause), calls)
    }

    // Who is offered Turbo.

    #[test]
    fn a_card_that_fits_is_offered_turbo() {
        let folder = Folder::new();
        let turbo = Turbo::open(Some(Files::of(folder.0.clone())), false);
        assert_eq!(turbo.view(&app(settings())), None, "the card has not been asked about yet");
        turbo.card_is(Some(card()));
        assert_eq!(turbo.view(&app(settings())), Some(View { stage: Stage::Offer { saved: 0, total: 2_174_828_879 }, card: true, locked: false }));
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
            turbo.card_is(Some(other));
            assert_eq!(shown(&turbo, &app(settings())), Some((stage, false)));
        }
    }
    #[test]
    fn without_a_card_of_nvidia_nothing_is_said() {
        let folder = Folder::new();
        let turbo = opened(&folder);
        turbo.card_is(None);
        assert_eq!(turbo.view(&app(settings())), None);
        // Somebody has built the app with Turbo beside the worker. And in Linux there is no Turbo.
        for turbo in [Turbo::open(Some(tiny(&folder)), true), Turbo::open(None, false)] {
            turbo.card_is(Some(card()));
            assert_eq!(turbo.view(&app(settings())), None);
        }
    }
    #[test]
    fn the_card_is_asked_about_once() {
        let folder = Folder::new();
        let turbo = Turbo::open(Some(tiny(&folder)), false);
        assert!(turbo.begin_card_question() && !turbo.begin_card_question());
        assert!(!Turbo::open(None, false).begin_card_question(), "Linux");
    }
    #[test]
    fn fields_with_other_settings_are_named() {
        let folder = Folder::new();
        let turbo = opened(&folder);
        let other = |fields: &[&'static str]| Some((Stage::OtherSettings { fields: fields.to_vec() }, false));
        assert_eq!(shown(&turbo, &app(Settings { python_path: "D:/my/python.exe".into(), ..settings() })), other(&["Python для Whisper"]));
        assert_eq!(shown(&turbo, &app(Settings { cuda_lib_path: "D:/nvidia".into(), ..with_model("medium") })), other(&["Модель распознавания", "Папка с библиотеками NVIDIA"]));
        for model in ["large-v3-turbo", " Large-V3-Turbo-Fast ", " AUTO "] { assert_eq!(shown(&turbo, &app(with_model(model))), offer(0, true), "{model}"); }
    }
    #[test]
    fn ones_own_folder_with_a_large_model_on_the_card_needs_nothing() {
        let folder = Folder::new();
        let turbo = opened(&folder);
        let settings = Settings { cuda_lib_path: "D:/nvidia".into(), ..settings() };
        let running = |model: &str, graphics_card: bool| {
            turbo.start(&settings, |graphics, asked| {
                assert_eq!((graphics.is_none(), asked), (true, "auto"));
                Ok(((), warmed(model, graphics_card, None)))
            }).unwrap();
            turbo.view(&app(settings.clone())).is_some()
        };
        for (model, graphics_card, told) in [("large-v3-turbo", true, false), ("large-v3-turbo-fast", true, false), ("large-v3", true, false),
            ("medium", true, true), ("large-v3-turbo", false, true)] {
            assert_eq!(running(model, graphics_card), told, "{model}");
        }
    }

    // What the main window shows.

    #[test]
    fn the_main_window_has_one_card_and_none_during_listening() {
        let folder = Folder::new();
        let turbo = opened(&folder);
        let mut state = app(settings());
        state.listening = true;
        assert_eq!(turbo.view(&state), Some(View { stage: Stage::Offer { saved: 0, total: 150 }, card: false, locked: true }));
        let mut state = app(settings());
        state.audio_ready = false;
        assert_eq!(turbo.view(&state), Some(View { stage: Stage::Offer { saved: 0, total: 150 }, card: true, locked: true }), "recognition starts anew");
        // The card about recognition itself comes first.
        state.recognition = Some(crate::recognition::Card::Starting);
        assert_eq!(turbo.view(&state), Some(View { stage: Stage::Offer { saved: 0, total: 150 }, card: false, locked: true }));
    }
    #[test]
    fn what_was_dismissed_stays_in_the_settings_alone() {
        let folder = Folder::new();
        let state = app(settings());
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
        let state = app(settings());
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
        let state = app(settings());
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
        let state = app(settings());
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
        let state = app(settings());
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
        let mut listening = app(settings());
        listening.listening = true;
        assert_eq!(shown(&turbo, &listening), Some((Stage::Waiting, false)));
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
        let state = app(settings());
        assert!(turbo.needs_a_restart(&settings()));
        let result = turbo.start(&settings(), |graphics, model| {
            let graphics = graphics.unwrap();
            assert_eq!((&graphics.folder, graphics.ways.as_str(), model), (&folder.0.join("nvidia-12.9.2.10"), "int8_float16,int8_float32", "auto"));
            assert_eq!(shown(&turbo, &state), Some((Stage::Starting, false)), "nobody has asked for it just now");
            Ok(((), warmed("large-v3-turbo-fast", true, Some("int8_float16"))))
        });
        assert_eq!(result.unwrap().1.model, "large-v3-turbo-fast");
        assert_eq!(shown(&turbo, &state), Some((Stage::Working { name: Some("NVIDIA GeForce GTX 1650".into()) }, false)));
        assert!(!turbo.needs_a_restart(&settings()));
    }
    #[test]
    fn a_start_nobody_waits_for_shows_in_the_settings_alone() {
        let folder = Folder::new();
        let turbo = installed(&folder);
        // The person has asked for this start, and its card goes with it.
        turbo.retry();
        start(&turbo, &settings(), None).0.unwrap();
        // The next one comes with other settings of the microphone, say.
        turbo.start(&settings(), |_, _| {
            assert_eq!(shown(&turbo, &app(settings())), Some((Stage::Starting, false)));
            Ok(((), warmed("large-v3-turbo-fast", true, Some("int8_float16"))))
        }).unwrap();
        assert!(matches!(shown(&turbo, &app(settings())), Some((Stage::Working { .. }, false))));
    }
    #[test]
    fn the_way_that_worked_goes_first_the_next_time() {
        let folder = Folder::new();
        let turbo = installed(&folder);
        turbo.start(&settings(), |_, _| Ok(((), warmed("large-v3-turbo-fast", true, Some("int8_float32"))))).unwrap();
        for turbo in [turbo, opened(&folder)] { assert_eq!(calls(&start(&turbo, &settings(), None).1), [(Some("int8_float32,int8_float16"), "auto")]); }
    }
    #[test]
    fn a_card_that_lets_down_leaves_recognition_to_the_processor() {
        let folder = Folder::new();
        let turbo = installed(&folder);
        let state = app(settings());
        let (result, started) = start(&turbo, &settings(), Some(Cause::CardMemory));
        assert_eq!((result, calls(&started)), (Ok(()), vec![ON_THE_CARD, (None, "auto")]));
        assert_eq!(shown(&turbo, &state), failed(Reason::CardMemory));
        assert!(!turbo.needs_a_restart(&settings()));
        assert_eq!(calls(&start(&turbo, &settings(), None).1), [(None, "auto")], "not until the person asks for it");
        turbo.retry();
        assert_eq!(shown(&turbo, &state), Some((Stage::Starting, true)));
        assert!(turbo.needs_a_restart(&settings()));
        for turbo in [turbo, opened(&folder)] { assert_eq!(calls(&start(&turbo, &settings(), None).1), [ON_THE_CARD]); }
    }
    #[test]
    fn turbo_chosen_by_its_name_is_not_left_to_the_processor() {
        let folder = Folder::new();
        for model in ["large-v3-turbo", "large-v3-turbo-fast"] {
            let turbo = installed(&folder);
            assert_eq!(calls(&start(&turbo, &with_model(model), Some(Cause::NoCard)).1), [ON_THE_CARD, (None, "auto")], "{model}");
            turbo.switch(false);
            assert_eq!(calls(&start(&turbo, &with_model(model), None).1), [(None, "auto")], "{model}");
            // One's own Python and one's own folder run what they ran before.
            assert_eq!(calls(&start(&turbo, &Settings { cuda_lib_path: "D:/nvidia".into(), ..with_model(model) }, None).1), [(None, model)]);
        }
        // Who never asked for Turbo of the button has a Turbo of one's own.
        let folder = Folder::new();
        let turbo = opened(&folder);
        for _ in 0..2 {
            assert_eq!(calls(&start(&turbo, &with_model("large-v3-turbo"), None).1), [(None, "large-v3-turbo")]);
            turbo.dismiss();
        }
        assert_eq!(calls(&start(&Turbo::open(None, false), &with_model("large-v3-turbo"), None).1), [(None, "large-v3-turbo")], "Linux");
    }
    #[test]
    fn the_name_of_turbo_does_not_stop_recognition_while_turbo_is_on_its_way() {
        let named = with_model("large-v3-turbo");
        let works = |turbo: &Turbo, when: &str| assert_eq!(calls(&start(turbo, &named, None).1), [(None, "auto")], "{when}");
        for lost in ["nvidia-12.9.2.10/nvidia/cublas/bin/cublasLt64_12.dll", "models/large-v3-turbo/model.bin"] {
            let folder = Folder::new();
            let turbo = installed(&folder);
            folder.put(lost, b"short");
            works(&turbo, "a part is broken");
            turbo.begin_install();
            works(&turbo, "it comes anew");
            turbo.ended(End::Cancelled);
            for turbo in [turbo, opened(&folder)] { works(&turbo, "it has not come"); }
        }
        let folder = Folder::new();
        drop(installed(&folder));
        for lost in ["nvidia-12.9.2.10", "models"] { fs::remove_dir_all(folder.0.join(lost)).unwrap(); }
        works(&opened(&folder), "somebody has cleaned the folder");
        let folder = Folder::new();
        let turbo = opened(&folder);
        turbo.begin_install();
        works(&turbo, "the first download");
        folder.put("nvidia-12.9.2.10.wheel.part/package.whl", &[7; 60]);
        turbo.ended(End::Cancelled);
        for turbo in [turbo, opened(&folder)] { works(&turbo, "a part of the first download"); }
        let folder = Folder::new();
        let turbo = opened(&folder);
        turbo.begin_install();
        turbo.ended(End::Refused(Reason::WrongText));
        for turbo in [turbo, opened(&folder)] { works(&turbo, "the card was refused"); }
    }
    #[test]
    fn what_is_not_the_fault_of_the_card_is_told_as_it_is() {
        let folder = Folder::new();
        for cause in [Cause::NoPackage("numpy".into()), Cause::NoLibrary, Cause::NoPython, Cause::NoWorker, Cause::NotStarted, Cause::DiedAtOnce] {
            let turbo = installed(&folder);
            let (result, started) = start(&turbo, &settings(), Some(cause.clone()));
            assert_eq!((result, calls(&started)), (Err(cause), vec![ON_THE_CARD]));
            // The next start tries the card again, and until then nothing is said about it.
            assert_eq!(shown(&turbo, &app(settings())), None);
            assert_eq!(calls(&start(&turbo, &settings(), None).1), [ON_THE_CARD]);
        }
    }
    #[test]
    fn lost_files_are_found_before_the_start() {
        for (lost, reason) in [("nvidia-12.9.2.10/nvidia/cublas/bin/cublasLt64_12.dll", Reason::LibraryBroken), ("models/large-v3-turbo/model.bin", Reason::ModelBroken)] {
            let folder = Folder::new();
            let turbo = installed(&folder);
            folder.put(lost, b"short");
            assert!(turbo.lost_files().unwrap().raw.starts_with("файлов нет или они другой длины: "), "the journal says what is wrong with the folder");
            let (result, started) = start(&turbo, &settings(), None);
            assert_eq!((result, calls(&started)), (Ok(()), vec![(None, "auto")]), "{lost}");
            assert_eq!(shown(&turbo, &app(settings())), failed(reason));
            // Only the lost part comes again.
            turbo.begin_install();
            assert_eq!(shown(&turbo, &app(settings())), Some((Stage::Downloading { saved: if reason == Reason::LibraryBroken { 50 } else { 100 }, total: 150, retrying: false }, true)));
            turbo.ended(End::Cancelled);
            assert!(matches!(shown(&turbo, &app(settings())), Some((Stage::Offer { .. }, true))), "{lost}");
        }
    }
    #[test]
    fn a_part_that_does_not_open_comes_anew_though_its_size_is_right() {
        let broken = Cause::ModelBroken { model: "large-v3-turbo".into(), own: true };
        for (cause, left, gone) in [(Cause::LibraryBroken, 50, "nvidia-12.9.2.10"), (broken, 100, "models/large-v3-turbo")] {
            let folder = Folder::new();
            let turbo = installed(&folder);
            start(&turbo, &settings(), Some(cause)).0.unwrap();
            turbo.begin_install();
            assert_eq!(shown(&turbo, &app(settings())), Some((Stage::Downloading { saved: left, total: 150, retrying: false }, true)));
            assert!(!folder.has(gone));
        }
    }
    #[test]
    fn a_worker_that_is_gone_in_the_middle_of_listening_lets_turbo_down() {
        let folder = Folder::new();
        for (why, reason) in [(None, Reason::NoAnswer), (Some(Cause::CardMemory), Reason::CardMemory), (Some(Cause::DiedAtOnce), Reason::NoAnswer)] {
            let turbo = installed(&folder);
            turbo.let_down(why.clone().map(|cause| StartFailure { cause, raw: "CUDA failed".into() }).as_ref());
            assert_ne!(shown(&turbo, &app(settings())), failed(reason), "Turbo did not run yet");
            start(&turbo, &settings(), None).0.unwrap();
            turbo.let_down(why.map(|cause| StartFailure { cause, raw: "CUDA failed".into() }).as_ref());
            assert_eq!(shown(&turbo, &app(settings())), failed(reason));
            assert!(!turbo.needs_a_restart(&settings()), "nothing runs on the card any more");
            assert_eq!(calls(&start(&turbo, &settings(), None).1), [(None, "auto")]);
        }
    }
    #[test]
    fn a_download_that_ends_with_other_settings_switches_nothing_on() {
        let folder = Folder::new();
        let turbo = opened(&folder);
        turbo.begin_install();
        lay(&folder);
        turbo.ended(End::Ready);
        let settings = Settings { cuda_lib_path: "D:/nvidia".into(), ..settings() };
        assert!(!turbo.needs_a_restart(&settings));
        assert_eq!(calls(&start(&turbo, &settings, None).1), [(None, "auto")]);
        assert_eq!(shown(&turbo, &app(settings)), Some((Stage::OtherSettings { fields: vec!["Папка с библиотеками NVIDIA"] }, false)));
    }

    // Off, on and away.

    #[test]
    fn turbo_goes_off_and_on() {
        let folder = Folder::new();
        let turbo = installed(&folder);
        let state = app(settings());
        start(&turbo, &settings(), None).0.unwrap();
        turbo.switch(false);
        assert!(turbo.needs_a_restart(&settings()), "the worker still holds the card");
        assert_eq!(calls(&start(&turbo, &settings(), None).1), [(None, "auto")]);
        assert!(!turbo.needs_a_restart(&settings()));
        for turbo in [&turbo, &opened(&folder)] { assert_eq!(shown(turbo, &state), Some((Stage::Off, false))); }
        turbo.switch(true);
        assert_eq!(shown(&turbo, &state), Some((Stage::Starting, true)));
        assert_eq!(calls(&start(&turbo, &settings(), None).1), [ON_THE_CARD]);
        // Off and on again is one more try after a failure too.
        turbo.let_down(None);
        turbo.switch(false);
        turbo.switch(true);
        assert_eq!(calls(&start(&turbo, &settings(), None).1), [ON_THE_CARD]);
    }
    #[test]
    fn a_removed_turbo_is_gone_and_does_not_come_back_by_itself() {
        let folder = Folder::new();
        let turbo = installed(&folder);
        let state = app(settings());
        folder.put("models/small/model.bin", b"small");
        start(&turbo, &settings(), None).0.unwrap();
        turbo.ask_removal();
        assert_eq!(shown(&turbo, &state), Some((Stage::Off, false)));
        assert!(turbo.needs_a_restart(&settings()) && folder.has("models/large-v3-turbo"), "the worker holds the files until it is closed");
        turbo.remove_if_asked();
        assert_eq!((folder.names(""), folder.names("models")), (vec!["models".to_string(), "turbo.json".into()], vec!["small".to_string()]));
        assert_eq!(calls(&start(&turbo, &with_model("large-v3-turbo"), None).1), [(None, "auto")], "a name in the settings must not stop recognition");
        for turbo in [&turbo, &opened(&folder)] { assert_eq!(shown(turbo, &state), offer(0, false)); }
        // Installed once more, it works at once.
        turbo.begin_install();
        lay(&folder);
        turbo.ended(End::Ready);
        turbo.remove_if_asked();
        assert_eq!(calls(&start(&turbo, &settings(), None).1), [ON_THE_CARD]);
    }
    #[test]
    fn a_removal_cut_short_goes_on_in_the_next_run() {
        let folder = Folder::new();
        installed(&folder).ask_removal();
        let turbo = opened(&folder);
        assert_eq!(shown(&turbo, &app(settings())), Some((Stage::Off, false)));
        turbo.remove_if_asked();
        assert_eq!(folder.names(""), ["models", "turbo.json"]);
        assert_eq!(shown(&turbo, &app(settings())), offer(0, false));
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
        assert_eq!(calls(&start(&turbo, &settings(), None).1), [(None, "auto")]);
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
            assert_eq!(shown(&opened(&folder), &app(settings())), offer(0, true), "{text}");
        }
        // A later version of the app may write more than this one knows.
        folder.put("turbo.json", br#"{"refused": "too_hot", "dismissed": true, "colour": "green"}"#);
        assert_eq!(shown(&opened(&folder), &app(settings())), Some((Stage::Refused { reason: Reason::NoAnswer.text().into() }, false)));
    }
    #[test]
    fn a_choice_that_cannot_be_written_down_acts_until_the_app_closes() {
        let folder = Folder::new();
        // A folder stands where the file should be.
        folder.put("turbo.json/x", b"");
        let turbo = opened(&folder);
        turbo.dismiss();
        assert_eq!(shown(&turbo, &app(settings())), offer(0, false));
        assert_eq!(shown(&opened(&folder), &app(settings())), offer(0, true));
    }

    // Words and buttons.

    #[test]
    fn every_reason_has_the_words_of_the_design() {
        let own = |cause: fn(String, bool) -> Cause| cause("large-v3-turbo".into(), true);
        for (cause, text) in [
            (Cause::NoCard, "Windows сейчас не видит видеокарту NVIDIA."),
            (Cause::CardMemory, "Не хватило памяти видеокарты. Закрой игры и другие программы, которые её занимают."),
            (Cause::WrongText, "Эта видеокарта расшифровала проверочную запись с ошибками."),
            (Cause::LibraryBroken, "Файлы Turbo повреждены."),
            (own(|model, own| Cause::ModelBroken { model, own }), "Файлы Turbo повреждены."),
            (Cause::NoModel("large-v3-turbo-fast".into()), "Файлы Turbo повреждены."),
            (own(|model, own| Cause::NoMemory { model, own }), "Не хватило памяти, чтобы загрузить модель. Закрой лишние программы."),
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
        let cases: [(Stage, &[Action]); 14] = [
            (Stage::Offer { saved: 0, total: 2 }, &[Install, Dismiss]),
            (Stage::Downloading { saved: 0, total: 2, retrying: false }, &[Cancel]),
            (Stage::Checking, &[]), (Stage::CheckingCard, &[]), (Stage::Waiting, &[]), (Stage::Starting, &[]),
            (Stage::DownloadFailed { reason: "x".into(), saved: 0, total: 2 }, &[Dismiss, Retry]),
            (Stage::Refused { reason: "x".into() }, &[Dismiss, Retry]),
            (Stage::Working { name: None }, &[SwitchOff, Remove]),
            (Stage::Off, &[SwitchOn, Remove]),
            (failed(false), &[Retry, SwitchOff, Remove]),
            (failed(true), &[DownloadAgain, SwitchOff, Remove]),
            (Stage::OtherSettings { fields: vec!["x"] }, &[]), (Stage::OldDriver, &[]),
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
        let state = app(settings());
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
        start(&turbo, &settings(), None).0.unwrap();
        let mut listening = app(settings());
        listening.listening = true;
        assert_eq!(turbo.press(SwitchOff, &listening), Next::Nothing, "the talk comes first");
        assert_eq!((turbo.press(SwitchOff, &state), shown(&turbo, &state)), (Next::Restart, Some((Stage::Off, false))));
        start(&turbo, &settings(), None).0.unwrap();
        assert_eq!((turbo.press(SwitchOn, &state), shown(&turbo, &state)), (Next::Restart, Some((Stage::Starting, true))));
        start(&turbo, &settings(), Some(Cause::CardMemory)).0.unwrap();
        // With Turbo here "Повторить" is one more start.
        assert_eq!((turbo.press(Retry, &state), shown(&turbo, &state)), (Next::Restart, Some((Stage::Starting, true))));
        start(&turbo, &settings(), Some(Cause::LibraryBroken)).0.unwrap();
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
            (Stage::OtherSettings { fields: vec!["Python для Whisper"] }, json!({"stage": "otherSettings", "fields": ["Python для Whisper"], "card": true, "locked": false})),
            (Stage::Failed { reason: "x".into(), again: true }, json!({"stage": "failed", "reason": "x", "again": true, "card": true, "locked": false})),
        ] { assert_eq!(said(stage), expected); }
        for (word, action) in [("install", Action::Install), ("downloadAgain", Action::DownloadAgain), ("cancel", Action::Cancel), ("dismiss", Action::Dismiss),
            ("retry", Action::Retry), ("switchOn", Action::SwitchOn), ("switchOff", Action::SwitchOff), ("remove", Action::Remove)] {
            assert_eq!(serde_json::from_value::<Action>(json!(word)).unwrap(), action);
        }
    }
}
