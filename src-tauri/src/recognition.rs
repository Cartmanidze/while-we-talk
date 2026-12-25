//! Speech recognition on this computer: where its parts lie, what `auto` in the settings means, why a start failed and
//! what the card in the window says about it.
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use serde::Serialize;
use serde_json::Value;

/// The word in the settings that leaves the choice to the app.
pub const AUTO: &str = "auto";

pub fn is_auto(setting: &str) -> bool { setting.trim().eq_ignore_ascii_case(AUTO) }

/// Where the parts of recognition lie.
pub struct Places {
    /// The Python that came with the app.
    pub python: PathBuf,
    pub worker: PathBuf,
    /// The script about the graphics card. Only the builds for Windows have it.
    pub graphics_card: PathBuf,
    /// The app's own models. None in Linux: `while-we-talk-setup-whisper` puts them where every program looks.
    pub models: Option<PathBuf>,
    /// The compiled files of the built-in Python.
    pub cache: PathBuf,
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
        Self {
            python: first(&["whisper", "python.exe"], &["vendor", "whisper", "python.exe"]),
            worker: resource("whisper_worker.py"),
            graphics_card: resource("graphics_card.py"),
            models: cfg!(windows).then(|| under(data, &["whisper", "models"])),
            cache: under(data, &["whisper", "cache"]),
        }
    }
}

/// The Python to start and whether it is the built-in one. In Linux a setting is always a path.
pub fn python(setting: &str, places: &Places) -> (PathBuf, bool) {
    if cfg!(windows) && is_auto(setting) { (places.python.clone(), true) } else { (setting.into(), false) }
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
    /// The name of the package.
    NoPackage(String),
    NoLibrary,
    /// The name of the model.
    NoModel(String),
    /// `own`: the model the app downloaded.
    ModelBroken { model: String, own: bool },
    NoMemory { model: String, own: bool },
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
            Self::NoPackage(_) => "no_package", Self::NoLibrary => "no_library", Self::NoModel(_) => "no_model",
            Self::ModelBroken { .. } => "model_broken", Self::NoMemory { .. } => "no_memory",
            Self::NoCard => "no_card", Self::CardMemory => "card_memory", Self::WrongText => "wrong_text", Self::LibraryBroken => "library_broken",
            Self::NoAnswer => "no_answer", Self::NoDevices => "no_devices", Self::Other => "other",
        }
    }
}

/// The cause in an error message of the worker. Without a code, or with an unknown one: Other.
pub fn cause_of(message: &Value) -> Cause {
    let text = |key: &str| message[key].as_str().unwrap_or_default().to_owned();
    let own = message["own"].as_bool().unwrap_or(false);
    match message["code"].as_str().unwrap_or_default() {
        "no_model" => Cause::NoModel(text("model")),
        "no_package" => Cause::NoPackage(text("package")),
        "no_library" => Cause::NoLibrary,
        "model_broken" => Cause::ModelBroken { model: text("model"), own },
        "no_memory" => Cause::NoMemory { model: text("model"), own },
        "no_card" => Cause::NoCard,
        "card_memory" => Cause::CardMemory,
        "wrong_text" => Cause::WrongText,
        "library_broken" => Cause::LibraryBroken,
        _ => Cause::Other,
    }
}

/// The model the button downloads.
pub const OWN_MODEL: &str = "small";

/// What the card in the window shows. None in `AppState`: no card.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "stage", rename_all = "camelCase")]
pub enum Card {
    /// `unopened`: another model is on this computer but did not open.
    Offer { unopened: Option<String>, saved: u64, total: u64 },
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
}

/// The second button of a failed start.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Remedy { BuiltInPython, Settings, DownloadAgain, Journal }

/// What the words depend on besides the cause. `choice`: the model in the settings. `saved` of `total` bytes of the
/// model of the button lie on the disk.
pub struct Facts<'a> { pub linux: bool, pub built_in: bool, pub python: &'a Path, pub choice: &'a str, pub saved: u64, pub total: u64 }

pub fn card(failure: &StartFailure, facts: &Facts) -> Card {
    let failed = |reason: String, remedy: Option<Remedy>| Card::StartFailed { reason, remedy };
    // The model of the button would do for these settings.
    let own_model_fits = is_auto(facts.choice) || facts.choice.trim() == OWN_MODEL;
    let offer = |unopened: Option<&String>| Card::Offer { unopened: unopened.cloned(), saved: facts.saved, total: facts.total };
    if facts.linux {
        let set_up = match &failure.cause {
            Cause::NoPython | Cause::NoPackage(_) => true,
            Cause::NoModel(_) | Cause::ModelBroken { .. } => own_model_fits,
            _ => false,
        };
        if set_up { return failed("Для расшифровки выполни в терминале команду while-we-talk-setup-whisper.".into(), None); }
    }
    match &failure.cause {
        Cause::NoModel(_) if own_model_fits => offer(None),
        Cause::ModelBroken { model, own: false } if own_model_fits => offer(Some(model)),
        // The same files once more would not fit into the memory either.
        // Without a name: it ran out before a model was opened.
        Cause::NoMemory { model, own: false } if own_model_fits && !facts.linux && !model.is_empty() && model != OWN_MODEL => offer(Some(model)),
        Cause::NoMemory { .. } => failed("Не хватило памяти, чтобы загрузить модель. Закрой лишние программы.".into(), None),
        Cause::ModelBroken { own: true, .. } => failed("Файлы модели повреждены.".into(), Some(Remedy::DownloadAgain)),
        Cause::ModelBroken { model, own: false } => failed(format!("Модель \"{model}\" не открывается. Возможно, она скачана не до конца. Скачай её заново или выбери в настройках \"auto\"."), Some(Remedy::Settings)),
        Cause::NoModel(model) => failed(format!("Модель \"{model}\" не найдена на этом компьютере. Выбери в настройках \"auto\" или другую модель."), Some(Remedy::Settings)),
        Cause::NoPython | Cause::NoPackage(_) | Cause::NoLibrary | Cause::DiedAtOnce if facts.built_in => damaged_set(),
        Cause::NoWorker => damaged_set(),
        Cause::NoPython => failed(format!("Python не найден: {}. Этот путь указан в настройках.", facts.python.display()), Some(Remedy::BuiltInPython)),
        Cause::NoPackage(package) => failed(format!("В Python из настроек нет пакета {package}."), Some(Remedy::BuiltInPython)),
        Cause::NoLibrary if !facts.linux => failed("Python из настроек не смог загрузить библиотеки распознавания.".into(), Some(Remedy::BuiltInPython)),
        Cause::NotStarted if !facts.linux => failed("Windows не дала запустить распознавание. Проверь, не отправил ли антивирус файлы While We Talk в карантин.".into(), None),
        Cause::NoAnswer => failed("Распознавание не ответило вовремя.".into(), Some(Remedy::Journal)),
        // The Linux part of the app tells in Russian what is wrong with the sound server.
        Cause::NoDevices if facts.linux => failed(failure.raw.clone(), Some(Remedy::Journal)),
        Cause::NoDevices => failed("Windows не показала микрофоны и колонки. Перезагрузи компьютер, если это повторится.".into(), Some(Remedy::Journal)),
        // With Turbo, `turbo.rs` has the words for what the card did, and recognition goes on without it.
        Cause::NoLibrary | Cause::NotStarted | Cause::DiedAtOnce | Cause::Other | Cause::NoCard | Cause::CardMemory | Cause::WrongText | Cause::LibraryBroken =>
            failed("Распознавание не запустилось. Подробности записаны в журнал.".into(), Some(Remedy::Journal)),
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
    /// Windows with the Python of the app. The path is what one's own Python would be.
    fn facts(choice: &str, saved: u64) -> Facts<'_> {
        Facts { linux: false, built_in: true, python: Path::new("D:/my/python.exe"), choice, saved, total: TOTAL }
    }
    /// The words of a failed start and its second button.
    fn told(cause: Cause, facts: &Facts) -> (String, Option<Remedy>) {
        match card(&failure(cause), facts) { Card::StartFailed { reason, remedy } => (reason, remedy), other => panic!("{other:?}") }
    }
    fn said(reason: &str, remedy: Option<Remedy>) -> (String, Option<Remedy>) { (reason.into(), remedy) }
    fn broken(model: &str, own: bool) -> Cause { Cause::ModelBroken { model: model.into(), own } }
    fn no_memory(model: &str, own: bool) -> Cause { Cause::NoMemory { model: model.into(), own } }
    const MEMORY: &str = "Не хватило памяти, чтобы загрузить модель. Закрой лишние программы.";
    const DAMAGED: &str = "Файлы распознавания удалены или повреждены. Установи While We Talk ещё раз: комнаты и настройки останутся.";
    const OTHER: &str = "Распознавание не запустилось. Подробности записаны в журнал.";
    const LINUX: &str = "Для расшифровки выполни в терминале команду while-we-talk-setup-whisper.";

    #[test]
    fn every_word_of_the_worker_has_its_cause() {
        let cases = [
            (json!({"code":"no_model","model":"small","own":false}), Cause::NoModel("small".into())),
            (json!({"code":"no_package","package":"numpy"}), Cause::NoPackage("numpy".into())),
            (json!({"code":"no_library"}), Cause::NoLibrary),
            (json!({"code":"model_broken","model":"medium","own":false}), broken("medium", false)),
            (json!({"code":"model_broken","model":"small","own":true}), broken("small", true)),
            (json!({"code":"no_memory","model":"small","own":true}), no_memory("small", true)),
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
        for choice in ["auto", " AUTO ", "small"] {
            for built_in in [true, false] {
                let facts = Facts { built_in, ..facts(choice, 0) };
                let offer = |unopened: Option<&str>| Card::Offer { unopened: unopened.map(String::from), saved: 0, total: TOTAL };
                assert_eq!(card(&failure(Cause::NoModel("small".into())), &facts), offer(None), "{choice}");
                assert_eq!(card(&failure(broken("small", false)), &facts), offer(Some("small")), "{choice}");
                assert_eq!(card(&failure(no_memory("medium", false)), &facts), offer(Some("medium")), "{choice}");
            }
        }
    }
    #[test]
    fn a_model_that_did_not_open_is_named_in_the_offer() {
        let card = card(&failure(broken("large-v3-turbo", false)), &facts("auto", 212_000_000));
        assert_eq!(card, Card::Offer { unopened: Some("large-v3-turbo".into()), saved: 212_000_000, total: TOTAL });
    }
    #[test]
    fn memory_too_small_for_the_model_of_the_button_is_no_reason_to_download_it() {
        // `small` lies in the common folder. The same files would come once more and not fit either.
        for own in [true, false] { assert_eq!(told(no_memory("small", own), &facts("auto", 0)), said(MEMORY, None)); }
    }
    #[test]
    fn memory_too_small_for_the_packages_offers_no_model() {
        // The worker did not come as far as a model, so it names none.
        for built_in in [true, false] {
            let cause = cause_of(&json!({"code":"no_memory","message":"MemoryError"}));
            assert_eq!(told(cause, &Facts { built_in, ..facts("auto", 0) }), said(MEMORY, None));
        }
    }
    #[test]
    fn a_model_named_in_the_settings_is_changed_there() {
        let facts = facts("medium", 0);
        assert_eq!(told(Cause::NoModel("medium".into()), &facts),
            said("Модель \"medium\" не найдена на этом компьютере. Выбери в настройках \"auto\" или другую модель.", Some(Remedy::Settings)));
        assert_eq!(told(broken("medium", false), &facts),
            said("Модель \"medium\" не открывается. Возможно, она скачана не до конца. Скачай её заново или выбери в настройках \"auto\".", Some(Remedy::Settings)));
        assert_eq!(told(no_memory("medium", false), &facts), said(MEMORY, None));
    }
    #[test]
    fn a_torn_model_of_the_app_is_downloaded_again() {
        for choice in ["auto", "small", "medium"] {
            assert_eq!(told(broken("small", true), &facts(choice, 0)), said("Файлы модели повреждены.", Some(Remedy::DownloadAgain)), "{choice}");
        }
    }
    #[test]
    fn ones_own_python_gives_way_to_the_built_in_one() {
        let facts = Facts { built_in: false, ..facts("auto", 0) };
        let instead = Some(Remedy::BuiltInPython);
        assert_eq!(told(Cause::NoPython, &facts), said("Python не найден: D:/my/python.exe. Этот путь указан в настройках.", instead));
        assert_eq!(told(Cause::NoPackage("numpy".into()), &facts), said("В Python из настроек нет пакета numpy.", instead));
        assert_eq!(told(Cause::NoLibrary, &facts), said("Python из настроек не смог загрузить библиотеки распознавания.", instead));
        // It is not known what is wrong with this Python.
        assert_eq!(told(Cause::DiedAtOnce, &facts), said(OTHER, Some(Remedy::Journal)));
    }
    #[test]
    fn a_damaged_set_asks_to_install_the_app_again() {
        for cause in [Cause::NoPython, Cause::NoPackage("numpy".into()), Cause::NoLibrary, Cause::DiedAtOnce, Cause::NoWorker] {
            assert_eq!(told(cause.clone(), &facts("auto", 0)), said(DAMAGED, None), "{cause:?}");
        }
        assert_eq!(told(Cause::NoWorker, &Facts { built_in: false, ..facts("auto", 0) }), said(DAMAGED, None), "the worker is a file of the app with any Python");
    }
    #[test]
    fn what_the_person_cannot_mend_leads_to_the_journal() {
        let facts = facts("auto", 0);
        assert_eq!(told(Cause::NotStarted, &facts),
            said("Windows не дала запустить распознавание. Проверь, не отправил ли антивирус файлы While We Talk в карантин.", None));
        assert_eq!(told(Cause::NoAnswer, &facts), said("Распознавание не ответило вовремя.", Some(Remedy::Journal)));
        assert_eq!(told(Cause::NoDevices, &facts),
            said("Windows не показала микрофоны и колонки. Перезагрузи компьютер, если это повторится.", Some(Remedy::Journal)));
        // What the card did is told by the card of Turbo. Should it ever come here, it has no words of its own.
        for cause in [Cause::Other, Cause::NoCard, Cause::CardMemory, Cause::WrongText, Cause::LibraryBroken] {
            assert_eq!(told(cause.clone(), &facts), said(OTHER, Some(Remedy::Journal)), "{cause:?}");
        }
    }
    #[test]
    fn linux_names_its_command() {
        let linux = |choice| Facts { linux: true, built_in: false, ..facts(choice, 0) };
        for cause in [Cause::NoPython, Cause::NoPackage("numpy".into()), Cause::NoModel("small".into()), broken("small", false)] {
            assert_eq!(told(cause.clone(), &linux("auto")), said(LINUX, None), "{cause:?}");
        }
        // The command brings `small` alone.
        assert_eq!(told(Cause::NoModel("medium".into()), &linux("medium")).1, Some(Remedy::Settings));
        assert_eq!(told(Cause::NoPython, &linux("medium")), said(LINUX, None));
        assert_eq!(told(no_memory("medium", false), &linux("auto")), said(MEMORY, None));
        for cause in [Cause::NotStarted, Cause::NoLibrary, Cause::DiedAtOnce, Cause::Other] {
            assert_eq!(told(cause.clone(), &linux("auto")), said(OTHER, Some(Remedy::Journal)), "{cause:?}");
        }
        // The Linux part of the app has its own words for a sound server that does not answer.
        let silent = StartFailure { cause: Cause::NoDevices, raw: "Не удалось подключиться к звуку.".into() };
        assert_eq!(card(&silent, &linux("auto")), Card::StartFailed { reason: "Не удалось подключиться к звуку.".into(), remedy: Some(Remedy::Journal) });
    }
    #[test]
    fn no_word_of_the_raw_text_reaches_the_window() {
        let causes = [Cause::NoPython, Cause::NoWorker, Cause::NotStarted, Cause::DiedAtOnce, Cause::NoPackage("numpy".into()), Cause::NoLibrary,
            Cause::NoModel("small".into()), broken("small", true), broken("medium", false), no_memory("small", true), no_memory("medium", false),
            Cause::NoCard, Cause::CardMemory, Cause::WrongText, Cause::LibraryBroken, Cause::NoAnswer, Cause::NoDevices, Cause::Other];
        for cause in causes {
            for (built_in, choice) in [(true, "auto"), (false, "auto"), (true, "medium"), (false, "medium")] {
                let shown = serde_json::to_string(&card(&failure(cause.clone()), &Facts { built_in, ..facts(choice, 0) })).unwrap();
                assert!(!shown.contains("Traceback"), "{cause:?}: {shown}");
            }
        }
    }
    #[test]
    fn the_window_reads_the_card_by_its_stage() {
        assert_eq!(serde_json::to_value(Card::StartFailed { reason: "x".into(), remedy: Some(Remedy::BuiltInPython) }).unwrap(),
            json!({"stage": "startFailed", "reason": "x", "remedy": "builtInPython"}));
        assert_eq!(serde_json::to_value(Card::Offer { unopened: None, saved: 1, total: 2 }).unwrap(),
            json!({"stage": "offer", "unopened": null, "saved": 1, "total": 2}));
        assert_eq!(serde_json::to_value(Card::Downloading { saved: 1, total: 2, retrying: true }).unwrap(),
            json!({"stage": "downloading", "saved": 1, "total": 2, "retrying": true}));
        assert_eq!(serde_json::to_value(Card::DownloadFailed { reason: "x".into(), saved: 1, total: 2 }).unwrap(),
            json!({"stage": "downloadFailed", "reason": "x", "saved": 1, "total": 2}));
        assert_eq!(serde_json::to_value([Card::Checking, Card::Starting]).unwrap(), json!([{"stage": "checking"}, {"stage": "starting"}]));
        assert_eq!(serde_json::to_value([Remedy::Settings, Remedy::DownloadAgain, Remedy::Journal]).unwrap(), json!(["settings", "downloadAgain", "journal"]));
    }
    #[test]
    fn only_a_button_that_downloads_starts_a_download() {
        let failed = |remedy| Card::StartFailed { reason: "x".into(), remedy };
        for card in [Card::Offer { unopened: None, saved: 0, total: 2 }, Card::DownloadFailed { reason: "x".into(), saved: 0, total: 2 }] {
            assert!(card.offers_download(false) && card.offers_download(true), "{card:?}");
        }
        assert!(failed(Some(Remedy::DownloadAgain)).offers_download(true));
        assert!(!failed(Some(Remedy::DownloadAgain)).offers_download(false), "a torn model has to go first");
        for card in [failed(None), failed(Some(Remedy::Settings)), Card::Starting, Card::Checking, Card::Downloading { saved: 0, total: 2, retrying: false }] {
            assert!(!card.offers_download(true) && !card.offers_download(false), "{card:?}");
        }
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
    #[test]
    fn auto_is_one_word_whatever_its_letters_and_spaces() {
        for word in ["auto", " AUTO ", "Auto\t"] { assert!(is_auto(word), "{word:?}"); }
        for path in ["", "auto.exe", r"C:\auto", "au to"] { assert!(!is_auto(path), "{path:?}"); }
    }
    #[test]
    fn a_path_in_the_settings_is_ones_own_python() {
        let places = Places { python: "built-in".into(), worker: "worker.py".into(), graphics_card: "graphics_card.py".into(), models: None, cache: "cache".into() };
        assert_eq!(python("/home/me/python", &places), (PathBuf::from("/home/me/python"), false));
        // The word belongs to Windows: in Linux a setting is always a path.
        assert_eq!(python(" AUTO ", &places), if cfg!(windows) { ("built-in".into(), true) } else { (" AUTO ".into(), false) });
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
        assert_eq!((during_development.python, during_development.worker, during_development.graphics_card), (project_python, project_worker, project_card));
        assert_eq!((&installed.python, &installed.worker, &installed.graphics_card), (&own_python, &own_worker, &own_card));
        assert_eq!(installed.cache, data.join("whisper/cache"));
        // One kind of slash: Python compares its folders letter by letter.
        let mixed = |path: &PathBuf| cfg!(windows) && path.to_string_lossy().contains('/');
        assert!(![&installed.python, &installed.worker, &installed.graphics_card, &installed.cache].into_iter().any(mixed), "{:?}", installed.python);
        // In Linux the models stay where while-we-talk-setup-whisper puts them.
        assert_eq!(installed.models, cfg!(windows).then(|| data.join("whisper/models")));
    }
    #[test]
    fn a_lost_file_is_looked_for_beside_the_app() {
        // An antivirus took the files away. The journal must name the folder of the app, not one of its developer.
        let (root, app, project) = folders();
        let places = Places::find(&app, &root.join("data"), &project);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!((places.python, places.worker), (app.join("whisper/python.exe"), app.join("resources/whisper_worker.py")));
    }
}
