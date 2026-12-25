//! Speech recognition on this computer: where its parts lie, why a start failed and what the card in the window says
//! about it.
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use serde::Serialize;
use serde_json::Value;

/// Where the parts of recognition lie.
pub struct Places {
    /// In Windows the Python that came with the app, in Linux the one of `while-we-talk-setup-whisper`.
    pub python: PathBuf,
    pub worker: PathBuf,
    /// The script about the graphics card. Only the builds for Windows have it.
    pub graphics_card: PathBuf,
    /// The app's own models. None in Linux: `while-we-talk-setup-whisper` puts them where every program looks.
    pub models: Option<PathBuf>,
    /// The compiled files of the Python that came with the app, so that nothing is written beside the app. None in Linux.
    pub cache: Option<PathBuf>,
}

impl Places {
    /// `app`: the folder of the installed app, `data`: where it keeps its big files, `project`: the repository it was
    /// built from. During development the parts lie there. A file that is nowhere is expected beside the app.
    pub fn find(app: &Path, data: &Path, project: &Path) -> Self {
        // Name by name, so that the path has the slashes of this system and no others.
        let under = |folder: &Path, names: &[&str]| names.iter().fold(folder.to_path_buf(), |path, name| path.join(name));
        let first = |own: &[&str], during_development: &[&str]| {
            let (own, other) = (under(app, own), under(project, during_development));
            if own.is_file() || !other.is_file() { own } else { other }
        };
        let resource = |name: &str| first(&["resources", name], &["src-tauri", "resources", name]);
        let big = |name: &str| cfg!(windows).then(|| under(data, &["whisper", name]));
        Self {
            #[cfg(windows)]
            python: first(&["whisper", "python.exe"], &["vendor", "whisper", "python.exe"]),
            #[cfg(target_os = "linux")]
            python: linux_python(),
            worker: resource("whisper_worker.py"),
            graphics_card: resource("graphics_card.py"),
            models: big("models"),
            cache: big("cache"),
        }
    }
}

/// The Python that `while-we-talk-setup-whisper` prepares.
#[cfg(target_os = "linux")]
pub fn linux_python() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share/while-we-talk/whisper/bin/python")
}

/// Without the `\\?\` that Tauri puts before its folders: Python keeps only a part of its compiled files with it.
pub fn plain(path: PathBuf) -> PathBuf {
    let shorter = path.to_str().and_then(|text| match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => Some(format!(r"\\{share}")),
        None => text.strip_prefix(r"\\?\").map(str::to_owned),
    });
    shorter.map_or(path, PathBuf::from)
}

/// Why recognition did not start. The window gets the words of `card`, the journal gets `raw`.
#[derive(Clone, Debug, PartialEq)]
pub struct StartFailure { pub cause: Cause, pub raw: String }

#[derive(Clone, Debug, PartialEq)]
pub enum Cause {
    NoPython, NoWorker,
    /// The system did not start the process.
    NotStarted,
    /// The process ended before its first message.
    DiedAtOnce,
    NoPackage, NoLibrary, NoModel,
    /// `own`: the model the app downloaded.
    ModelBroken { own: bool },
    NoMemory,
    /// The graphics card let the libraries of the app down: the driver does not see it, its own memory is too small, it
    /// read the phrase of the check wrong, or a library does not open. `turbo.rs` goes on without the card.
    NoCard, CardMemory, WrongText, LibraryBroken,
    NoAnswer, NoDevices, Other,
}

impl Cause {
    /// The cause in one word, for the journal. What the worker names itself has its word.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoPython => "no_python", Self::NoWorker => "no_worker", Self::NotStarted => "not_started", Self::DiedAtOnce => "died_at_once",
            Self::NoPackage => "no_package", Self::NoLibrary => "no_library", Self::NoModel => "no_model",
            Self::ModelBroken { .. } => "model_broken", Self::NoMemory => "no_memory",
            Self::NoCard => "no_card", Self::CardMemory => "card_memory", Self::WrongText => "wrong_text", Self::LibraryBroken => "library_broken",
            Self::NoAnswer => "no_answer", Self::NoDevices => "no_devices", Self::Other => "other",
        }
    }
}

/// The cause in an error message of the worker. Without a code, or with an unknown one: Other.
pub fn cause_of(message: &Value) -> Cause {
    match message["code"].as_str().unwrap_or_default() {
        "no_model" => Cause::NoModel,
        "no_package" => Cause::NoPackage,
        "no_library" => Cause::NoLibrary,
        "model_broken" => Cause::ModelBroken { own: message["own"].as_bool().unwrap_or(false) },
        "no_memory" => Cause::NoMemory,
        "no_card" => Cause::NoCard,
        "card_memory" => Cause::CardMemory,
        "wrong_text" => Cause::WrongText,
        "library_broken" => Cause::LibraryBroken,
        _ => Cause::Other,
    }
}

/// The usual model: it works on every computer, and the button downloads it.
pub const OWN_MODEL: &str = "small";

/// What people call the model the worker has loaded.
pub fn name_of(model: &str) -> &'static str { if model == OWN_MODEL { "обычная модель" } else { "модель Turbo" } }

/// What the card in the window shows. None in `AppState`: no card.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "stage", rename_all = "camelCase")]
pub enum Card {
    /// `unopened`: the model is on this computer, where another program put it, but did not open. `manual`: an earlier
    /// version worked here with what the person had set up by hand, and this one does not use that.
    Offer { unopened: bool, manual: bool, saved: u64, total: u64 },
    Downloading { saved: u64, total: u64, retrying: bool },
    Checking, Starting,
    DownloadFailed { reason: String, saved: u64, total: u64 },
    StartFailed { reason: String, remedy: Option<Remedy> },
}

impl Card {
    /// The card has a button that downloads the model. `fresh`: the one that takes a torn model away first.
    pub fn offers_download(&self, fresh: bool) -> bool {
        match self {
            Self::Offer { .. } | Self::DownloadFailed { .. } => true,
            Self::StartFailed { remedy, .. } => fresh && *remedy == Some(Remedy::DownloadAgain),
            _ => false,
        }
    }
    /// Nothing goes on by itself: the person has to press something.
    pub fn waits_for_the_person(&self) -> bool { matches!(self, Self::Offer { .. } | Self::DownloadFailed { .. } | Self::StartFailed { .. }) }
}

/// The second button of a failed start.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Remedy { DownloadAgain, Journal }

/// What the words depend on besides the cause. `by_hand`: see `recognition_by_hand` in `core.rs`. `saved` of `total` bytes
/// of the usual model lie on the disk.
pub struct Facts { pub linux: bool, pub by_hand: bool, pub saved: u64, pub total: u64 }

pub fn card(failure: &StartFailure, facts: &Facts) -> Card {
    let failed = |reason: &str, remedy: Option<Remedy>| Card::StartFailed { reason: reason.into(), remedy };
    let offer = |unopened| Card::Offer { unopened, manual: facts.by_hand, saved: facts.saved, total: facts.total };
    match failure.cause {
        // That command brings the Python, its packages and the model.
        Cause::NoPython | Cause::NoPackage | Cause::NoModel | Cause::ModelBroken { .. } if facts.linux =>
            failed("Для расшифровки выполни в терминале команду while-we-talk-setup-whisper.", None),
        Cause::NoModel => offer(false),
        Cause::ModelBroken { own: false } => offer(true),
        Cause::ModelBroken { own: true } => failed("Файлы модели повреждены.", Some(Remedy::DownloadAgain)),
        // The same files once more would not fit into the memory either.
        Cause::NoMemory => failed("Не хватило памяти, чтобы загрузить модель. Закрой лишние программы.", None),
        Cause::NoWorker => damaged_set(),
        Cause::NoPython | Cause::NoPackage | Cause::NoLibrary | Cause::DiedAtOnce if !facts.linux => damaged_set(),
        Cause::NotStarted if !facts.linux => failed("Windows не дала запустить распознавание. Проверь, не отправил ли антивирус файлы While We Talk в карантин.", None),
        Cause::NoAnswer => failed("Распознавание не ответило вовремя.", Some(Remedy::Journal)),
        // The Linux part of the app tells in Russian what is wrong with the sound server.
        Cause::NoDevices if facts.linux => failed(&failure.raw, Some(Remedy::Journal)),
        Cause::NoDevices => failed("Windows не показала микрофоны и колонки. Перезагрузи компьютер, если это повторится.", Some(Remedy::Journal)),
        // With Turbo, `turbo.rs` has the words for what the card did, and recognition goes on without it.
        _ => failed("Распознавание не запустилось. Подробности записаны в журнал.", Some(Remedy::Journal)),
    }
}

/// Files the installer put there are gone or damaged.
fn damaged_set() -> Card {
    Card::StartFailed { reason: "Файлы распознавания удалены или повреждены. Установи While We Talk ещё раз: комнаты и настройки останутся.".into(), remedy: None }
}

/// One start at a time. A start asked for meanwhile runs right after it.
#[derive(Default)]
pub struct StartGate { state: Mutex<Starts> }
#[derive(Default)]
struct Starts { running: bool, once_more: bool }

impl StartGate {
    /// False: one is running and will run once more.
    pub fn begin(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.running { state.once_more = true; return false; }
        state.running = true;
        true
    }
    /// True: start again.
    pub fn end(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        state.running = false;
        std::mem::take(&mut state.once_more)
    }
    pub fn running(&self) -> bool { self.state.lock().unwrap().running }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TOTAL: u64 = 486_212_372;
    fn failure(cause: Cause) -> StartFailure { StartFailure { cause, raw: "Traceback: No module named 'numpy'".into() } }
    const WINDOWS: Facts = Facts { linux: false, by_hand: false, saved: 0, total: TOTAL };
    const IN_LINUX: Facts = Facts { linux: true, by_hand: false, saved: 0, total: 0 };
    /// The words of a failed start and its second button.
    fn told(cause: Cause, facts: &Facts) -> (String, Option<Remedy>) {
        match card(&failure(cause), facts) { Card::StartFailed { reason, remedy } => (reason, remedy), other => panic!("{other:?}") }
    }
    fn said(reason: &str, remedy: Option<Remedy>) -> (String, Option<Remedy>) { (reason.into(), remedy) }
    const TORN: Cause = Cause::ModelBroken { own: true };
    const TORN_ELSEWHERE: Cause = Cause::ModelBroken { own: false };
    const MEMORY: &str = "Не хватило памяти, чтобы загрузить модель. Закрой лишние программы.";
    const DAMAGED: &str = "Файлы распознавания удалены или повреждены. Установи While We Talk ещё раз: комнаты и настройки останутся.";
    const OTHER: &str = "Распознавание не запустилось. Подробности записаны в журнал.";
    const LINUX: &str = "Для расшифровки выполни в терминале команду while-we-talk-setup-whisper.";

    #[test]
    fn every_word_of_the_worker_has_its_cause() {
        let cases = [
            (json!({"code":"no_model","own":false}), Cause::NoModel),
            (json!({"code":"no_package"}), Cause::NoPackage),
            (json!({"code":"no_library"}), Cause::NoLibrary),
            (json!({"code":"model_broken","own":false}), TORN_ELSEWHERE),
            (json!({"code":"model_broken","own":true}), TORN),
            (json!({"code":"no_memory","own":true}), Cause::NoMemory),
            (json!({"code":"no_card"}), Cause::NoCard),
            (json!({"code":"card_memory"}), Cause::CardMemory),
            (json!({"code":"wrong_text"}), Cause::WrongText),
            (json!({"code":"library_broken"}), Cause::LibraryBroken),
            (json!({"code":"other"}), Cause::Other),
        ];
        for (message, cause) in cases {
            assert_eq!(cause_of(&message), cause, "{message}");
            assert_eq!(cause.code(), message["code"], "the journal has the word of the worker");
        }
        for message in [json!({}), json!({"code":"a word of a later version"}), json!({"code":7})] {
            assert_eq!(cause_of(&message), Cause::Other, "{message}");
        }
    }
    #[test]
    fn without_a_model_the_app_offers_its_own() {
        for (cause, unopened) in [(Cause::NoModel, false), (TORN_ELSEWHERE, true)] {
            // Whoever set an earlier version up by hand had recognition before the update: the card says what has changed.
            for by_hand in [false, true] {
                let facts = Facts { saved: 212_000_000, by_hand, ..WINDOWS };
                assert_eq!(card(&failure(cause.clone()), &facts), Card::Offer { unopened, manual: by_hand, saved: 212_000_000, total: TOTAL });
            }
        }
    }
    #[test]
    fn a_torn_model_of_the_app_is_downloaded_again() {
        assert_eq!(told(TORN, &WINDOWS), said("Файлы модели повреждены.", Some(Remedy::DownloadAgain)));
    }
    #[test]
    fn memory_too_small_for_the_model_is_no_reason_to_download_it_again() {
        for facts in [&WINDOWS, &IN_LINUX] { assert_eq!(told(Cause::NoMemory, facts), said(MEMORY, None)); }
    }
    #[test]
    fn a_damaged_set_asks_to_install_the_app_again() {
        for cause in [Cause::NoPython, Cause::NoPackage, Cause::NoLibrary, Cause::DiedAtOnce, Cause::NoWorker] {
            assert_eq!(told(cause.clone(), &WINDOWS), said(DAMAGED, None), "{cause:?}");
        }
        assert_eq!(told(Cause::NoWorker, &IN_LINUX), said(DAMAGED, None), "the worker is a file of the app in Linux too");
    }
    #[test]
    fn what_the_person_cannot_mend_leads_to_the_journal() {
        assert_eq!(told(Cause::NotStarted, &WINDOWS),
            said("Windows не дала запустить распознавание. Проверь, не отправил ли антивирус файлы While We Talk в карантин.", None));
        assert_eq!(told(Cause::NoAnswer, &WINDOWS), said("Распознавание не ответило вовремя.", Some(Remedy::Journal)));
        assert_eq!(told(Cause::NoDevices, &WINDOWS),
            said("Windows не показала микрофоны и колонки. Перезагрузи компьютер, если это повторится.", Some(Remedy::Journal)));
        // What the card did is told by the card of Turbo. Should it ever come here, it has no words of its own.
        for cause in [Cause::Other, Cause::NoCard, Cause::CardMemory, Cause::WrongText, Cause::LibraryBroken] {
            assert_eq!(told(cause.clone(), &WINDOWS), said(OTHER, Some(Remedy::Journal)), "{cause:?}");
        }
    }
    #[test]
    fn linux_names_its_command() {
        // It brings the Python, the packages and the model, and brings them anew when they are torn.
        for cause in [Cause::NoPython, Cause::NoPackage, Cause::NoModel, TORN_ELSEWHERE] {
            assert_eq!(told(cause.clone(), &IN_LINUX), said(LINUX, None), "{cause:?}");
        }
        for cause in [Cause::NotStarted, Cause::NoLibrary, Cause::DiedAtOnce, Cause::Other] {
            assert_eq!(told(cause.clone(), &IN_LINUX), said(OTHER, Some(Remedy::Journal)), "{cause:?}");
        }
        // The Linux part of the app has its own words for a sound server that does not answer.
        let silent = StartFailure { cause: Cause::NoDevices, raw: "Не удалось подключиться к звуку.".into() };
        assert_eq!(card(&silent, &IN_LINUX), Card::StartFailed { reason: "Не удалось подключиться к звуку.".into(), remedy: Some(Remedy::Journal) });
    }
    #[test]
    fn no_word_of_the_raw_text_reaches_the_window() {
        for cause in [Cause::NoPython, Cause::NoWorker, Cause::NotStarted, Cause::DiedAtOnce, Cause::NoPackage, Cause::NoLibrary, Cause::NoModel, TORN,
            TORN_ELSEWHERE, Cause::NoMemory, Cause::NoCard, Cause::CardMemory, Cause::WrongText, Cause::LibraryBroken, Cause::NoAnswer, Cause::NoDevices, Cause::Other] {
            let shown = serde_json::to_string(&card(&failure(cause.clone()), &WINDOWS)).unwrap();
            assert!(!shown.contains("Traceback"), "{cause:?}: {shown}");
        }
    }
    #[test]
    fn the_window_reads_the_card_by_its_stage() {
        assert_eq!(serde_json::to_value(Card::StartFailed { reason: "x".into(), remedy: Some(Remedy::DownloadAgain) }).unwrap(),
            json!({"stage": "startFailed", "reason": "x", "remedy": "downloadAgain"}));
        assert_eq!(serde_json::to_value(Card::Offer { unopened: true, manual: false, saved: 1, total: 2 }).unwrap(),
            json!({"stage": "offer", "unopened": true, "manual": false, "saved": 1, "total": 2}));
        assert_eq!(serde_json::to_value(Card::Downloading { saved: 1, total: 2, retrying: true }).unwrap(),
            json!({"stage": "downloading", "saved": 1, "total": 2, "retrying": true}));
        assert_eq!(serde_json::to_value(Card::DownloadFailed { reason: "x".into(), saved: 1, total: 2 }).unwrap(),
            json!({"stage": "downloadFailed", "reason": "x", "saved": 1, "total": 2}));
        assert_eq!(serde_json::to_value([Card::Checking, Card::Starting]).unwrap(), json!([{"stage": "checking"}, {"stage": "starting"}]));
        assert_eq!(serde_json::to_value(Remedy::Journal).unwrap(), json!("journal"));
    }
    #[test]
    fn only_a_button_that_downloads_starts_a_download() {
        let failed = |remedy| Card::StartFailed { reason: "x".into(), remedy };
        for card in [Card::Offer { unopened: false, manual: false, saved: 0, total: 2 }, Card::DownloadFailed { reason: "x".into(), saved: 0, total: 2 }] {
            assert!(card.offers_download(false) && card.offers_download(true), "{card:?}");
        }
        assert!(failed(Some(Remedy::DownloadAgain)).offers_download(true));
        assert!(!failed(Some(Remedy::DownloadAgain)).offers_download(false), "a torn model has to go first");
        for card in [failed(None), failed(Some(Remedy::Journal)), Card::Starting, Card::Checking, Card::Downloading { saved: 0, total: 2, retrying: false }] {
            assert!(!card.offers_download(true) && !card.offers_download(false), "{card:?}");
        }
    }
    #[test]
    fn a_card_that_waits_for_the_person_is_told_from_one_at_work() {
        let failed = Card::StartFailed { reason: "x".into(), remedy: None };
        for card in [Card::Offer { unopened: false, manual: false, saved: 0, total: 2 }, Card::DownloadFailed { reason: "x".into(), saved: 0, total: 2 }, failed] {
            assert!(card.waits_for_the_person(), "{card:?}");
        }
        for card in [Card::Starting, Card::Checking, Card::Downloading { saved: 0, total: 2, retrying: false }] { assert!(!card.waits_for_the_person(), "{card:?}"); }
    }
    #[test]
    fn each_model_has_a_name_for_people() {
        assert_eq!((name_of("small"), name_of("large-v3-turbo-fast")), ("обычная модель", "модель Turbo"));
    }
    #[test]
    fn a_start_asked_for_meanwhile_runs_after_the_one_that_runs() {
        let gate = StartGate::default();
        assert!(gate.begin() && !gate.begin() && !gate.begin());
        assert!(gate.running());
        assert!(gate.end() && !gate.running());
        assert!(gate.begin() && !gate.end());
    }
    #[test]
    fn a_path_loses_the_long_form() {
        let plain = |path: &str| plain(path.into()).to_string_lossy().into_owned();
        assert_eq!(plain(r"\\?\C:\Users\Анна Тест\x"), r"C:\Users\Анна Тест\x");
        assert_eq!(plain(r"\\?\UNC\server\share\x"), r"\\server\share\x");
        assert_eq!(plain(r"C:\x"), r"C:\x");
        assert_eq!(plain("/usr/lib/x"), "/usr/lib/x");
    }
    /// Folders of an app and of its project in a new temporary folder. The caller removes the parent.
    fn folders() -> (PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("wwt-places Анна Тест {:032x}", rand::random::<u128>()));
        let (app, project) = (root.join("app"), root.join("project"));
        for folder in [&app, &project] { std::fs::create_dir_all(folder).unwrap(); }
        (root, app, project)
    }
    fn put(file: PathBuf) -> PathBuf {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "").unwrap();
        file
    }
    #[test]
    fn the_parts_beside_the_app_come_before_those_of_the_project() {
        let (root, app, project) = folders();
        let data = root.join("data");
        let project_python = put(project.join("vendor/whisper/python.exe"));
        let project_worker = put(project.join("src-tauri/resources/whisper_worker.py"));
        let project_card = put(project.join("src-tauri/resources/graphics_card.py"));
        let during_development = Places::find(&app, &data, &project);
        let own_python = put(app.join("whisper/python.exe"));
        let own_worker = put(app.join("resources/whisper_worker.py"));
        let own_card = put(app.join("resources/graphics_card.py"));
        let installed = Places::find(&app, &data, &project);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!((&during_development.worker, &during_development.graphics_card), (&project_worker, &project_card));
        assert_eq!((&installed.worker, &installed.graphics_card), (&own_worker, &own_card));
        if cfg!(windows) {
            assert_eq!((&during_development.python, &installed.python), (&project_python, &own_python));
            assert_eq!((&installed.models, &installed.cache), (&Some(data.join("whisper/models")), &Some(data.join("whisper/cache"))));
        } else {
            // Linux has the Python of while-we-talk-setup-whisper, wherever the app lies. That command puts the models where
            // every program looks, and nothing of that Python lies beside the app.
            for places in [&during_development, &installed] { assert!(places.python.ends_with(".local/share/while-we-talk/whisper/bin/python"), "{:?}", places.python); }
            assert_eq!((installed.models, installed.cache), (None, None));
            return;
        }
        // One kind of slash: Python compares its folders letter by letter.
        let parts = [&installed.python, &installed.worker, &installed.graphics_card, installed.models.as_ref().unwrap(), installed.cache.as_ref().unwrap()];
        assert!(!parts.into_iter().any(|path| path.to_string_lossy().contains('/')), "{parts:?}");
    }
    #[test]
    fn a_lost_file_is_looked_for_beside_the_app() {
        // An antivirus took the files away. The journal must name the folder of the app, not one of its developer.
        let (root, app, project) = folders();
        let places = Places::find(&app, &root.join("data"), &project);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(places.worker, app.join("resources/whisper_worker.py"));
        if cfg!(windows) { assert_eq!(places.python, app.join("whisper/python.exe")); }
    }
}
