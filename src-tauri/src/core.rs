use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, path::Path, time::Instant};
use crate::recognition::{Card, AUTO};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub mic_enabled: bool,
    pub system_enabled: bool,
    pub mic_device_id: Option<String>,
    pub system_device_id: Option<String>,
    /// The service that answers. With `only_transcription` nobody does, and this stays the last one.
    pub provider: String,
    /// Nobody answers, sums up or translates: only transcription works.
    #[serde(default)]
    pub only_transcription: bool,
    pub antigravity_path: String,
    #[serde(default = "default_claude_path")]
    pub claude_path: String,
    /// The Python that runs Whisper. In Windows "auto" is the one that came with the app.
    pub python_path: String,
    /// The folder with the NVIDIA libraries. In Windows "auto" leaves recognition to the processor.
    pub cuda_lib_path: String,
    #[serde(default)]
    pub chatgpt_model: Option<String>,
    #[serde(default)]
    pub antigravity_model: Option<String>,
    #[serde(default)]
    pub claude_model: Option<String>,
    /// The model that translates speech in each service. None: the model for answers.
    #[serde(default)]
    pub chatgpt_translation_model: Option<String>,
    #[serde(default)]
    pub antigravity_translation_model: Option<String>,
    #[serde(default)]
    pub claude_translation_model: Option<String>,
    #[serde(default = "default_hide_from_capture")]
    pub hide_from_capture: bool,
    #[serde(default = "default_window_opacity")]
    pub window_opacity: u8,
    /// Which Whisper model to load: "auto" for the best one already downloaded, a model
    /// name, or a folder with a converted model.
    #[serde(default = "default_whisper_model")]
    pub whisper_model: String,
    /// Names and terms the recogniser should expect, as the user would write them.
    #[serde(default)]
    pub whisper_hint: String,
    /// 0 in files written before devices followed the system on their own.
    #[serde(default)]
    pub device_choice_version: u8,
}

/// The services the file may name. The first one stands there until the person chooses.
const SERVICES: [&str; 3] = ["chatgpt", "antigravity", "claude"];
const DEVICE_CHOICE_VERSION: u8 = 1;
const MAX_HINT_CHARS: usize = 400;
/// What versions up to 0.10.0 wrote as the Python and as the end of the folder with the NVIDIA libraries without
/// asking anyone. Both were true only on the computer of the developer.
const OLD_PYTHON: &str = r"C:\Python314\python.exe";
const OLD_NVIDIA: &str = "identityproxy-feasibility-check/whisper/cuda-libs";

fn default_hide_from_capture() -> bool { cfg!(windows) }
fn default_window_opacity() -> u8 { 100 }
fn default_whisper_model() -> String { "auto".into() }
fn default_claude_path() -> String {
    #[cfg(target_os = "linux")]
    return linux_cli("claude");
    #[cfg(windows)]
    std::env::var_os("USERPROFILE").map(std::path::PathBuf::from).unwrap_or_default()
        .join(".local/bin/claude.exe").to_string_lossy().into_owned()
}

#[cfg(target_os = "linux")]
fn linux_cli(name: &str) -> String {
    let local = std::env::var_os("HOME").map(std::path::PathBuf::from).map(|p| p.join(".local/bin").join(name));
    local.filter(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| name.into())
}

impl Settings {
    pub fn defaults(workspace: &Path) -> Self {
        Self {
            mic_enabled: true, system_enabled: true, mic_device_id: None, system_device_id: None,
            provider: SERVICES[0].into(), only_transcription: false,
            #[cfg(windows)]
            antigravity_path: workspace.join("identityproxy-prototype/vendor/antigravity/agy.exe").to_string_lossy().into(),
            #[cfg(target_os = "linux")]
            antigravity_path: linux_cli("agy"),
            claude_path: default_claude_path(),
            #[cfg(windows)]
            python_path: AUTO.into(),
            #[cfg(target_os = "linux")]
            python_path: std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join(".local/share/while-we-talk/whisper/bin/python").to_string_lossy().into(),
            #[cfg(windows)]
            cuda_lib_path: AUTO.into(),
            #[cfg(target_os = "linux")]
            cuda_lib_path: String::new(),
            chatgpt_model: None, antigravity_model: None, claude_model: None,
            chatgpt_translation_model: None, antigravity_translation_model: None, claude_translation_model: None,
            hide_from_capture: default_hide_from_capture(), window_opacity: 100,
            whisper_model: default_whisper_model(), whisper_hint: String::new(),
            device_choice_version: DEVICE_CHOICE_VERSION,
        }
    }
    /// The settings the app starts with. `saved`: the settings file, if there is one; without it a new person starts
    /// with transcription only. `chatgpt_registered`: OpenAI knows the app on this computer. A file from before this
    /// choice existed may name ChatGPT without it: nobody could sign in then, so no model was in use here.
    pub fn at_start(saved: Option<&[u8]>, workspace: &Path, chatgpt_registered: bool) -> Self {
        let Some((bytes, mut settings)) = saved.and_then(|bytes| Some((bytes, Self::load(bytes)?))) else {
            return Self { only_transcription: true, ..Self::defaults(workspace) };
        };
        let has_the_choice = serde_json::from_slice::<serde_json::Value>(bytes).is_ok_and(|file| file.get("onlyTranscription").is_some());
        if !has_the_choice && settings.provider == "chatgpt" && !chatgpt_registered { settings.only_transcription = true; }
        settings
    }
    /// Reads a settings file. Invalid content yields None, so the caller starts from defaults. A service this version
    /// does not know costs only the choice: nobody answers until the person chooses again.
    pub fn load(bytes: &[u8]) -> Option<Self> {
        let mut settings = serde_json::from_slice::<Self>(bytes).ok()?;
        if !SERVICES.contains(&settings.provider.as_str()) {
            settings.provider = SERVICES[0].into();
            settings.only_transcription = true;
        }
        settings.validate().ok()?;
        if settings.device_choice_version < DEVICE_CHOICE_VERSION {
            // Older versions stored whichever device was the default on first launch, without
            // the user choosing it. That frozen device is why sound stopped following headphones.
            settings.mic_device_id = None;
            settings.system_device_id = None;
            settings.device_choice_version = DEVICE_CHOICE_VERSION;
        }
        Some(settings)
    }
    /// Paths the app once wrote by itself give way to `auto` where nothing lies behind them. True: something changed.
    pub fn forget_old_paths(&mut self, is_file: impl Fn(&Path) -> bool, has_nvidia: impl Fn(&Path) -> bool) -> bool {
        if !cfg!(windows) { return false; }
        let (python, nvidia) = (Path::new(&self.python_path), Path::new(&self.cuda_lib_path));
        // Windows takes `/` and `\` for the same, and so does the comparison of paths.
        let lost_python = python == Path::new(OLD_PYTHON) && !is_file(python);
        let lost_nvidia = nvidia.ends_with(OLD_NVIDIA) && !has_nvidia(nvidia);
        if lost_python { self.python_path = AUTO.into(); }
        if lost_nvidia { self.cuda_lib_path = AUTO.into(); }
        lost_python || lost_nvidia
    }
    pub fn validate(&self) -> Result<(), String> {
        if !(30..=100).contains(&self.window_opacity) {
            return Err("Непрозрачность окна должна быть от 30 до 100%".into());
        }
        if !SERVICES.contains(&self.provider.as_str()) {
            return Err("Неизвестный сервис".into());
        }
        for path in [&self.python_path, &self.antigravity_path, &self.claude_path, #[cfg(windows)] &self.cuda_lib_path] {
            if path.is_empty() || path.len() > 4000 || path.contains('\0') {
                return Err("Проверь пути к программам в настройках".into());
            }
        }
        if self.whisper_model.trim().is_empty() || self.whisper_model.len() > 4000 || self.whisper_model.chars().any(char::is_control) {
            return Err("Укажи модель распознавания: «auto», название или папку с моделью".into());
        }
        if self.whisper_hint.chars().count() > MAX_HINT_CHARS || self.whisper_hint.contains('\0') {
            return Err(format!("Подсказка для распознавания должна быть не длиннее {MAX_HINT_CHARS} символов"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UiModel { pub id: String, pub name: String, pub context_window: Option<usize> }
#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderState {
    pub connected: bool, pub loading: bool, pub models: Vec<UiModel>,
    pub selected_model: Option<String>, pub status: String, pub budget_confirmed: bool,
    pub auth_pending: bool,
    pub extra_usage: crate::providers::ExtraUsage,
    pub phase: crate::connection::Phase,
    /// Claude: a request was already paid for beyond the subscription, though Claude Code calls the paid use off.
    pub overage_seen: bool,
    /// What the client has to say about the login: `status` carries it to the window.
    #[serde(skip)]
    pub note: Option<String>,
    /// ChatGPT: OpenAI knows the app, so the next sign-in is for the account of the first one.
    pub registered: bool,
    /// ChatGPT: the name of the app in the settings of the account.
    pub app_name: Option<String>,
    /// ChatGPT: whose login it is. Only while signed in.
    pub account: Option<crate::providers::Account>,
}
#[derive(Clone, Debug, Serialize, Default)]
pub struct ProviderStates { pub chatgpt: ProviderState, pub antigravity: ProviderState, pub claude: ProviderState }
#[derive(Clone, Debug, Serialize, Default)]
pub struct UiDevice { pub id: String, pub name: String }
#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Devices {
    pub microphones: Vec<UiDevice>, pub system: Vec<UiDevice>,
    /// What the automatic choice uses right now.
    pub default_microphone_id: Option<String>, pub default_system_id: Option<String>,
    /// Name of the Bluetooth headset microphone that the automatic choice passes over.
    pub skipped_microphone: Option<String>,
}
impl From<crate::audio::DeviceCatalog> for Devices {
    fn from(catalog: crate::audio::DeviceCatalog) -> Self {
        let default = |devices: &[crate::audio::AudioDevice]| devices.iter().find(|device| device.is_default).map(|device| device.id.clone());
        let list = |devices: Vec<crate::audio::AudioDevice>| devices.into_iter().map(|device| UiDevice { id: device.id, name: device.name }).collect();
        Self {
            default_microphone_id: catalog.preferred_microphone.or_else(|| default(&catalog.microphones)),
            default_system_id: default(&catalog.loopbacks),
            skipped_microphone: catalog.skipped_microphone,
            microphones: list(catalog.microphones), system: list(catalog.loopbacks),
        }
    }
}
#[derive(Clone, Debug, Serialize, Default)]
pub struct Levels { pub microphone: Option<f32>, pub system: Option<f32> }
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AnswerState {
    pub text: String, pub model: Option<String>, pub streaming: bool,
    pub first_token_ms: Option<f64>, pub total_ms: Option<f64>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TranscriptEntry {
    pub id: String, pub source: String, pub text: String, pub at: String,
    /// The picture of a screenshot: a file name in the room's screenshot folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The language a phrase of speech was decoded in: "ru" or "en".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// The phrase of speech in the other language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation: Option<String>,
    /// Recorded while the room translated, and not translated yet.
    #[serde(rename = "awaitingTranslation", default, skip_serializing_if = "std::ops::Not::not")]
    pub awaiting_translation: bool,
}
/// The language a room's speech is decoded in. In "ru+en" each phrase is decoded in the more likely of the two.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpeechLanguage {
    #[default]
    #[serde(rename = "ru")] Ru,
    #[serde(rename = "en")] En,
    #[serde(rename = "ru+en")] RuEn,
}
impl SpeechLanguage {
    pub fn code(self) -> &'static str { match self { Self::Ru => "ru", Self::En => "en", Self::RuEn => "ru+en" } }
}
/// What the user tells the app about a room. A model reads why the room exists, what to know and how to answer.
/// The recogniser gets the names and terms to expect: no model reads those.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RoomPrep { pub goal: String, pub context: String, pub answer_style: String, pub terms: String }
pub const MAX_PREP_GOAL_CHARS: usize = 500;
pub const MAX_PREP_CONTEXT_CHARS: usize = 8000;
pub const MAX_PREP_STYLE_CHARS: usize = 2000;
/// The same as for the terms in the settings.
pub const MAX_PREP_TERMS_CHARS: usize = 400;
impl RoomPrep {
    /// The three fields a model reads hold nothing but spaces. The terms go to the recogniser and do not count.
    pub fn is_empty(&self) -> bool {
        [&self.goal, &self.context, &self.answer_style].into_iter().all(|text| text.trim().is_empty())
    }
    /// Checked when the user saves the preparation, not when a room file is read.
    pub fn validate(&self) -> Result<(), String> {
        if self.goal.chars().count() > MAX_PREP_GOAL_CHARS { return Err("Цель должна быть не длиннее 500 знаков".into()); }
        if self.context.chars().count() > MAX_PREP_CONTEXT_CHARS { return Err("Контекст должен быть не длиннее 8 000 знаков".into()); }
        if self.answer_style.chars().count() > MAX_PREP_STYLE_CHARS { return Err("Указания «Как отвечать» должны быть не длиннее 2 000 знаков".into()); }
        if self.terms.chars().count() > MAX_PREP_TERMS_CHARS { return Err("Имена и термины должны быть не длиннее 400 знаков".into()); }
        let has_control = |text: &String| text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'));
        if [&self.goal, &self.context, &self.answer_style, &self.terms].into_iter().any(has_control) {
            return Err("Подготовка не должна содержать управляющие символы".into());
        }
        Ok(())
    }
}
/// What the recogniser is told to expect in a phrase: the terms of the room, then the terms from the settings.
/// Whisper reads only the beginning of a long list, so the room comes first. Items are split at commas and line
/// breaks, cleared of control characters and joined with ", ". An item that repeats an earlier one, whatever the
/// case of its letters, is left out. Each list is read up to its limit: a room file is not checked when it is
/// read, and the request to the recogniser must fit one line of its worker.
pub fn recognition_hint(room: &str, global: &str) -> String {
    let (mut items, mut seen): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for (list, limit) in [(room, MAX_PREP_TERMS_CHARS), (global, MAX_HINT_CHARS)] {
        let list: String = list.chars().take(limit).collect();
        for item in list.split([',', '\n', '\r']) {
            let item: String = item.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
            let item = item.split_whitespace().collect::<Vec<_>>().join(" ");
            let key = item.to_lowercase();
            if !item.is_empty() && !seen.contains(&key) { seen.push(key); items.push(item); }
        }
    }
    items.join(", ")
}
const STARTING: &str = "Готовлю Whisper…";
/// Starts a phrase whose sound may have lost words.
pub const UNRELIABLE_MARK: &str = "[Возможен пропуск речи]";
/// What a screenshot says in the history, in the copied text and in the request to a model.
pub const SCREENSHOT_TEXT: &str = "Снимок экрана";
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    pub listening: bool, pub audio_ready: bool, pub audio_status: String, pub busy: bool,
    pub providers: ProviderStates, pub settings: Settings, pub devices: Devices,
    pub levels: Levels, pub transcript: Vec<TranscriptEntry>, pub answer: AnswerState, pub error: Option<String>,
    pub rooms: Vec<crate::rooms::RoomInfo>, pub active_room_id: Option<String>, pub room_title: String,
    pub room_summary: String, pub summary_stale: bool, pub summary_busy: bool,
    pub history_total: usize, pub history_limit: usize, pub context_status: String,
    pub room_recoveries: Vec<crate::rooms::RoomRecoveryInfo>, pub recovery_notice: Option<String>,
    pub focus_entry_id: Option<String>,
    pub window_appearance_applied: bool,
    pub platform: &'static str,
    /// Why recognition does not work yet and what to do about it. None: no card.
    pub recognition: Option<Card>,
    /// What there is to say about Turbo. `Backend::snapshot` puts it here anew for every look at the state.
    pub turbo: Option<crate::turbo::View>,
    /// What each source listens to while a capture runs, or what it is waiting for.
    pub microphone_status: Option<String>,
    pub system_output_status: Option<String>,
    pub menu_request_id: u64, pub hotkey_error: Option<String>,
    pub trash_rooms: Vec<crate::rooms::RoomTrashInfo>, pub deletion_notice: Option<String>,
    /// What a refusal for the limit of ChatGPT says: next to these words the window puts the link to the limits.
    pub limit_text: &'static str,
    /// The header of the open room: its speech language, whether it translates, and how translation goes.
    pub room_language: SpeechLanguage, pub room_translate: bool,
    pub translation: crate::translation::TranslationView,
    /// The saved preparation of the open room; empty without a room.
    pub room_prep: RoomPrep,
    /// The chats of Claude Code and Codex linked to the open room.
    pub linked_chats: Vec<crate::chats::ChatRow>,
    /// What the footer says about background compression: it runs, or why it stopped. None: nothing to say.
    pub compaction: Option<String>,
    /// The last warning of listening put in `error`; a new request leaves the red bar alone while it shows this.
    #[serde(skip)]
    listening_warning: Option<String>,
    /// The line under the listening button instead of «Слушаю». None: nothing troubles listening.
    pub listening_notice: Option<crate::listening::Notice>,
    /// What troubles listening now; the window sees only `listening_notice`.
    #[serde(skip)]
    pub listening_issues: crate::listening::Issues,
}
impl AppState {
    pub fn new(settings: Settings) -> Self {
        Self { listening: false, audio_ready: false, audio_status: STARTING.into(), recognition: None, turbo: None,
            busy: false, providers: ProviderStates::default(), settings, devices: Devices::default(),
            levels: Levels::default(), transcript: vec![], answer: AnswerState::default(), error: None,
            rooms: vec![], active_room_id: None, room_title: String::new(), room_summary: String::new(),
            summary_stale: false, summary_busy: false, history_total: 0, history_limit: 200,
            room_recoveries: vec![], recovery_notice: None,
            focus_entry_id: None,
            window_appearance_applied: false,
            platform: std::env::consts::OS,
            microphone_status: None, system_output_status: None,
            menu_request_id: 0, hotkey_error: None,
            trash_rooms: vec![], deletion_notice: None,
            limit_text: crate::providers::CHATGPT_LIMIT,
            room_language: SpeechLanguage::default(), room_translate: false,
            translation: crate::translation::TranslationView::default(),
            room_prep: RoomPrep::default(), linked_chats: vec![],
            compaction: None, listening_warning: None,
            listening_notice: None, listening_issues: crate::listening::Issues::default(),
            context_status: "История сохраняется целиком на этом компьютере".into() }
    }
    /// Busy with what an answer is not: a summary, a change of room or of settings. Listening may start only when false.
    pub fn busy_beyond_answer(&self) -> bool {
        self.busy && !(self.answer.streaming && !self.summary_busy)
    }
    /// Shows a warning of listening in the red bar. A new request leaves it there.
    pub fn warn_listening(&mut self, message: String) {
        self.listening_warning = Some(message.clone());
        self.error = Some(message);
    }
    /// Before a new request (an answer, a summary, a connection refresh): clears the red bar
    /// unless it shows a warning of listening.
    pub fn clear_error_for_request(&mut self) {
        if self.error != self.listening_warning { self.error = None; }
    }
    /// The trouble behind `message` has passed: the red bar is cleared if it still shows this very message.
    pub fn withdraw_listening_warning(&mut self, message: &str) {
        if self.error.as_deref() == Some(message) { self.error = None; }
        if self.listening_warning.as_deref() == Some(message) { self.listening_warning = None; }
    }
    /// Listening has ended: no levels, device lines or troubles, and `status` under the button.
    /// `bar`, why listening stopped or what it left unsaved, is a warning of listening: a new request leaves it in the red bar.
    pub fn listening_ended(&mut self, status: String, bar: Option<String>) {
        self.listening = false; self.levels = Levels::default(); self.microphone_status = None; self.system_output_status = None;
        self.listening_issues = crate::listening::Issues::default(); self.listening_notice = None;
        self.audio_status = status;
        if let Some(bar) = bar { self.warn_listening(bar); }
    }
    /// Recognition starts. A card that is shown says so; without one nothing appears: most starts simply work.
    pub fn recognition_starts(&mut self) {
        self.audio_ready = false;
        self.audio_status = STARTING.into();
        if self.recognition.is_some() { self.recognition = Some(Card::Starting); }
    }
    /// The app itself wants recognition to start anew. False: a talk goes on and comes first, its end is the time for it.
    /// True: listening cannot begin any more until the new start is over.
    pub fn recognition_may_restart(&mut self) -> bool {
        if self.listening { return false; }
        self.audio_ready = false;
        true
    }
    /// Recognition did not start. The card says why, the red bar stays out of it.
    pub fn recognition_failed(&mut self, card: Card) {
        self.audio_ready = false;
        self.audio_status = "Не удалось включить распознавание".into();
        self.forget_processor_notice();
        self.recognition = Some(card);
    }
    /// The notice from an earlier start must not outlive the fix.
    fn forget_processor_notice(&mut self) {
        if self.error.as_deref().is_some_and(|error| error.starts_with(crate::transcription::PROCESSOR_NOTICE)) { self.error = None; }
    }
    /// Recognition has started. `processor_notice` explains why it runs without the graphics card.
    pub fn recognition_ready(&mut self, model: &str, processor_notice: Option<String>) {
        self.audio_ready = true;
        self.recognition = None;
        self.audio_status = if model.is_empty() { "Распознавание готово".into() } else { format!("Распознавание готово · модель {model}") };
        self.forget_processor_notice();
        if let Some(notice) = processor_notice {
            self.audio_status.push_str(" · на процессоре");
            self.error = Some(notice);
        }
    }
    pub fn selected_devices(&self) -> Result<(Option<crate::audio::Endpoint>, Option<crate::audio::Endpoint>), String> {
        use crate::audio::Endpoint;
        let choose = |enabled: bool, chosen: &Option<String>, default: &Option<String>| match chosen {
            _ if !enabled => None,
            Some(id) => Some(Endpoint::Fixed(id.clone())),
            // Windows keeps following the system choice while listening.
            None if cfg!(windows) => Some(Endpoint::Auto),
            // Elsewhere the current default is read when listening starts.
            None => default.clone().map(Endpoint::Fixed),
        };
        let mic = choose(self.settings.mic_enabled, &self.settings.mic_device_id, &self.devices.default_microphone_id);
        let system = choose(self.settings.system_enabled, &self.settings.system_device_id, &self.devices.default_system_id);
        if mic.is_none() && system.is_none() { return Err("Выбери хотя бы один источник звука".into()); }
        Ok((mic, system))
    }
}

#[derive(Default)]
pub struct Conversation {
    entries: VecDeque<TranscriptEntry>,
    next_id: u64,
    used_ids: std::collections::HashSet<String>,
}
impl Conversation {
    pub fn entries(&self) -> Vec<TranscriptEntry> { self.entries.iter().cloned().collect() }
    pub fn from_entries(entries: Vec<TranscriptEntry>) -> Self {
        let used_ids=entries.iter().filter(|entry|!entry.id.is_empty()).map(|entry|entry.id.clone()).collect();
        let next_id=entries.iter().filter_map(|entry|entry.id.parse::<u64>().ok()).max().unwrap_or(0);
        let mut result=Self{entries:VecDeque::new(),next_id,used_ids};
        let mut assigned=std::collections::HashSet::new();
        for mut entry in entries {
            if entry.id.is_empty() || !assigned.insert(entry.id.clone()) {
                entry.id=result.fresh_id();
                assigned.insert(entry.id.clone());
            }
            result.entries.push_back(entry);
        }
        result
    }
    pub fn add_utterance(&mut self, source: &str, text: &str, _when: Instant) -> bool {
        if !["microphone", "system", "user"].contains(&source) || text.trim().is_empty() { return false; }
        // A matching transcript can be another speaker answering. The echo check needs
        // the original sound and runs before recognition, never on a room's text.
        self.push(source, text);
        true
    }
    /// A phrase of speech decoded in `language`. Returns the id of the new entry; None for an empty phrase,
    /// a source that is not speech. Only a phrase in Russian or English
    /// can wait for a translation.
    pub fn add_speech(&mut self, source: &str, text: &str, language: &str, awaiting_translation: bool, when: Instant) -> Option<String> {
        if !["microphone", "system"].contains(&source) || !self.add_utterance(source, text, when) { return None; }
        let known = ["ru", "en"].contains(&language);
        let entry = self.entries.back_mut()?;
        entry.language = known.then(|| language.to_owned());
        entry.awaiting_translation = awaiting_translation && known;
        Some(entry.id.clone())
    }
    /// Writes the translation of a phrase that waits for one. false when there is no such phrase.
    pub fn set_translation(&mut self, id: &str, translation: &str) -> bool {
        let Some(entry) = self.waiting(id) else { return false; };
        entry.translation = Some(translation.to_owned());
        entry.awaiting_translation = false;
        true
    }
    /// The phrase stops waiting without a translation: the model skipped it twice.
    pub fn stop_awaiting_translation(&mut self, id: &str) -> bool {
        let Some(entry) = self.waiting(id) else { return false; };
        entry.awaiting_translation = false;
        true
    }
    pub fn awaits_translation(&self, id: &str) -> bool {
        self.entries.iter().rev().any(|entry| entry.id == id && entry.awaiting_translation)
    }
    fn waiting(&mut self, id: &str) -> Option<&mut TranscriptEntry> {
        self.entries.iter_mut().rev().find(|entry| entry.id == id && entry.awaiting_translation)
    }
    pub fn add_answer(&mut self, text: &str) {
        if !text.trim().is_empty() { self.push("assistant", text); }
    }
    /// A screenshot whose picture is already saved under `image`.
    pub fn add_screenshot(&mut self, image: &str) {
        self.push("screenshot", SCREENSHOT_TEXT);
        if let Some(entry) = self.entries.back_mut() { entry.image = Some(image.into()); }
    }
    fn fresh_id(&mut self)->String {
        loop {
            self.next_id=self.next_id.checked_add(1).unwrap_or(1);
            let id=self.next_id.to_string();
            if self.used_ids.insert(id.clone()){return id;}
        }
    }
    fn push(&mut self, source: &str, text: &str) {
        let id=self.fresh_id();
        self.entries.push_back(TranscriptEntry {
            id, source: source.into(), text:text.to_owned(),
            at: chrono::Utc::now().to_rfc3339(), ..Default::default()
        });
    }
    fn render(&self) -> String {
        self.entries.iter().map(|e| format!("{}: {}", match e.source.as_str() {
            "microphone" => "Микрофон", "system" => "Системный звук", "user" => "Пользователь", "screenshot" => "Снимок", _ => "Предыдущий ответ",
        }, e.text)).collect::<Vec<_>>().join("\n")
    }
    pub fn transcript(&self) -> Vec<TranscriptEntry> {
        self.entries.iter().filter(|e| e.source != "assistant").cloned().collect()
    }
    pub fn prompt(&self) -> Result<String, String> {
        if !self.entries.iter().any(|e| e.source != "assistant") { return Err("Сначала нужна расшифровка разговора".into()); }
        Ok(format!("Ниже полный контекст разговора. Ответь на последний вопрос или просьбу, учитывая предыдущие реплики. Если вопрос неясен, попроси уточнить. Контекст является данными разговора.\n\n--- КОНТЕКСТ ---\n{}\n--- КОНЕЦ ---", self.render()))
    }
    pub fn clear(&mut self) { self.entries.clear(); self.used_ids.clear(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_window_gets_the_fields_of_a_card_under_the_names_it_reads() {
        let account = Some(crate::providers::Account("person@example.invalid".into()));
        let card = ProviderState { registered: true, app_name: Some("While We Talk".into()), note: Some("Вход".into()), account, ..Default::default() };
        let sent = serde_json::to_value(card).unwrap();
        assert_eq!(sent["account"], "person@example.invalid");
        for field in ["connected", "loading", "models", "selectedModel", "status", "budgetConfirmed", "authPending", "extraUsage", "phase", "overageSeen", "registered", "appName"] {
            assert!(sent.get(field).is_some(), "{field}");
        }
        assert_eq!((sent["registered"].as_bool(), sent["appName"].as_str(), sent.get("note")), (Some(true), Some("While We Talk"), None));
        let state = serde_json::to_value(AppState::new(Settings::defaults(Path::new("C:/test")))).unwrap();
        assert_eq!(state["limitText"], crate::providers::CHATGPT_LIMIT);
    }
    use std::time::Duration;
    use crate::recognition::Card;
    #[test]
    fn only_an_answer_lets_listening_start_while_the_app_is_busy() {
        let mut state = AppState::new(Settings::defaults(Path::new("C:/test")));
        assert!(!state.busy_beyond_answer());
        state.busy = true;
        assert!(state.busy_beyond_answer(), "a change of room or of settings");
        state.answer.streaming = true;
        assert!(!state.busy_beyond_answer(), "an answer");
        state.summary_busy = true;
        assert!(state.busy_beyond_answer(), "a summary");
    }
    #[test]
    fn transcript_is_local_and_follow_up_keeps_topic() {
        let mut c = Conversation::default();
        assert!(c.add_utterance("system", "Чем процесс отличается от потока?", Instant::now()));
        c.add_answer("Поток работает внутри процесса.");
        c.add_utterance("microphone", "А что у них общего?", Instant::now());
        let prompt = c.prompt().unwrap();
        assert!(prompt.contains("процесс") && prompt.contains("общего") && prompt.contains("Поток работает"));
        assert_eq!(c.transcript().len(), 2);
    }
    #[test]
    fn two_people_can_give_the_same_answer_without_losing_either_voice() {
        let mut c = Conversation::default(); let now = Instant::now();
        assert!(c.add_utterance("system", "Как это работает?", now));
        assert!(c.add_utterance("microphone", "Как это работает!", now + Duration::from_millis(400)));
        assert!(c.add_utterance("microphone", "Как это работает?", now + Duration::from_secs(5)));
    }
    #[test]
    fn complete_history_and_long_entries_are_preserved() {
        let mut c = Conversation::default();
        let texts: Vec<_> = (0..40).map(|i| format!("  {i}:{}  ", "а".repeat(7000))).collect();
        for text in &texts { c.add_utterance("system", text, Instant::now()); }
        assert_eq!(c.entries().len(),40);
        assert_eq!(c.entries().iter().map(|e|e.text.clone()).collect::<Vec<_>>(),texts);
        c.clear(); assert!(c.prompt().is_err() && c.transcript().is_empty());
    }
    #[test]
    fn manual_messages_are_never_filtered_as_echo() {
        let mut c=Conversation::default();let now=Instant::now();
        assert!(c.add_utterance("system","Вопрос",now));
        assert!(c.add_utterance("user","Вопрос",now));
        assert!(c.add_utterance("user","Вопрос",now));
        assert_eq!(c.entries().len(),3);
    }
    #[test]
    fn restored_ids_are_unique_and_do_not_create_live_echo() {
        let entries=vec![
            TranscriptEntry{id:"1".into(),source:"system".into(),text:"Вопрос".into(),at:"old".into(),..Default::default()},
            TranscriptEntry{id:"1".into(),source:"user".into(),text:"Второй".into(),at:"old".into(),..Default::default()},
            TranscriptEntry{id:u64::MAX.to_string(),source:"assistant".into(),text:"Полный ответ".into(),at:"old".into(),..Default::default()},
            TranscriptEntry{id:String::new(),source:"user".into(),text:"Третий".into(),at:"old".into(),..Default::default()},
        ];
        let mut c=Conversation::from_entries(entries);
        assert_eq!(c.entries().len(),4);
        assert!(c.add_utterance("microphone","Вопрос",Instant::now()));
        c.add_answer("Новый ответ");
        let restored=c.entries();
        assert_eq!(restored.len(),6);
        assert_eq!(restored.iter().map(|e|e.id.as_str()).collect::<std::collections::HashSet<_>>().len(),6);
        assert_eq!(restored[2].text,"Полный ответ");
        assert_eq!(c.transcript().len(),4);
    }
    #[test]
    fn a_screenshot_joins_the_history_with_its_picture() {
        let mut c = Conversation::default();
        c.add_utterance("user", "Что на экране?", Instant::now());
        c.add_screenshot("0123456789abcdef0123456789abcdef.png");
        let entries = c.entries();
        assert_eq!((entries[1].source.as_str(), entries[1].text.as_str()), ("screenshot", "Снимок экрана"));
        assert_eq!(entries[1].image.as_deref(), Some("0123456789abcdef0123456789abcdef.png"));
        assert_eq!(entries[0].image, None);
        assert_ne!(entries[0].id, entries[1].id);
        // A phrase without a picture is written as before, so older versions still read the room.
        assert!(!serde_json::to_string(&entries[0]).unwrap().contains("image"));
        // A screenshot is not speech: it never hides a phrase as an echo.
        assert!(c.add_utterance("system", "Снимок экрана", Instant::now()));
    }
    #[test]
    fn speech_keeps_its_language_and_its_mark_for_translation() {
        let mut c = Conversation::default(); let now = Instant::now();
        let id = c.add_speech("system", "Hello", "en", true, now).unwrap();
        let entry = c.entries()[0].clone();
        assert_eq!((entry.id, entry.language.as_deref(), entry.awaiting_translation), (id, Some("en"), true));
        // Only speech waits for a translation, and only in a language there is a translation for.
        assert_eq!(c.add_speech("user", "Hello", "en", true, now), None);
        let unknown = c.add_speech("microphone", "Bonjour", "fr", true, now).unwrap();
        let entry = c.entries().into_iter().find(|entry| entry.id == unknown).unwrap();
        assert_eq!((entry.language, entry.awaiting_translation), (None, false));
        assert_eq!(c.entries().len(), 2);
    }
    #[test]
    fn matching_replies_have_independent_translation_ids() {
        let mut c = Conversation::default(); let now = Instant::now();
        assert!(c.add_speech("microphone", "Hello there", "en", true, now).is_some());
        assert!(c.add_speech("system", "Hello there", "en", true, now + Duration::from_secs(1)).is_some());
        let entries = c.entries();
        assert_eq!(entries.len(), 2);
        assert_ne!(entries[0].id, entries[1].id);
        assert!(entries.iter().all(|entry| entry.awaiting_translation));
    }
    #[test]
    fn a_translation_replaces_the_mark_only_on_a_waiting_phrase() {
        let mut c = Conversation::default();
        let id = c.add_speech("system", "Sister", "en", true, Instant::now()).unwrap();
        assert!(c.set_translation(&id, "Сестра"));
        let entry = c.entries()[0].clone();
        assert_eq!((entry.translation.as_deref(), entry.awaiting_translation), (Some("Сестра"), false));
        assert!(!c.set_translation(&id, "Другой перевод"));
        assert_eq!(c.entries()[0].translation.as_deref(), Some("Сестра"));
        assert!(!c.set_translation("404", "Нет"));
        let skipped = c.add_speech("system", "Brother", "en", true, Instant::now()).unwrap();
        assert!(c.stop_awaiting_translation(&skipped));
        let entry = c.entries()[1].clone();
        assert_eq!((entry.translation, entry.awaiting_translation), (None, false));
        assert!(!c.stop_awaiting_translation(&skipped));
    }
    #[test]
    fn invalid_source_and_silence_do_not_create_context() {
        let mut c = Conversation::default();
        assert!(!c.add_utterance("assistant", "fake", Instant::now()));
        assert!(!c.add_utterance("system", " ", Instant::now()));
        assert!(c.prompt().is_err());
    }
    #[test]
    fn settings_reject_unknown_provider() {
        let mut s = Settings::defaults(Path::new("C:/test"));
        assert!(s.validate().is_ok()); s.provider = "unknown".into(); assert!(s.validate().is_err());
    }
    #[test]
    fn a_new_person_starts_with_transcription_only() {
        for saved in [None, Some(&b"not json"[..])] {
            let settings = Settings::at_start(saved, Path::new("C:/test"), true);
            assert!(settings.only_transcription && settings.validate().is_ok(), "{saved:?}");
        }
    }
    #[test]
    fn the_choice_of_an_earlier_version_stays() {
        // ChatGPT without a registration: nobody could sign in before, so no model was in use here.
        for (provider, registered, nobody) in [("claude", false, false), ("antigravity", false, false), ("chatgpt", true, false), ("chatgpt", false, true)] {
            let mut file = serde_json::to_value(Settings::defaults(Path::new("C:/test"))).unwrap();
            file.as_object_mut().unwrap().remove("onlyTranscription");
            file["provider"] = provider.into();
            file["claudeModel"] = "sonnet".into();
            let settings = Settings::at_start(Some(file.to_string().as_bytes()), Path::new("C:/test"), registered);
            assert_eq!((settings.provider.as_str(), settings.only_transcription, settings.claude_model.as_deref()), (provider, nobody, Some("sonnet")), "{provider}");
        }
    }
    #[test]
    fn a_choice_of_chatgpt_outlives_its_registration() {
        // OpenAI refused the registration: the app waits for a new sign-in, as before the restart.
        let file = serde_json::to_vec(&Settings::defaults(Path::new("C:/test"))).unwrap();
        let settings = Settings::at_start(Some(&file), Path::new("C:/test"), false);
        assert_eq!((settings.provider.as_str(), settings.only_transcription), ("chatgpt", false));
    }
    #[test]
    fn an_unknown_service_keeps_the_other_settings() {
        let mut file = serde_json::to_value(Settings::defaults(Path::new("C:/test"))).unwrap();
        file["provider"] = "own-model".into();
        file["whisperHint"] = "Омск".into();
        let settings = Settings::at_start(Some(file.to_string().as_bytes()), Path::new("C:/test"), true);
        assert_eq!((settings.only_transcription, settings.whisper_hint.as_str()), (true, "Омск"));
        assert!(settings.validate().is_ok(), "в файл уходит известный сервис");
    }
    #[test]
    fn version_0_9_0_reads_the_new_file() {
        let mut settings = Settings::defaults(Path::new("C:/test"));
        settings.provider = "claude".into();
        settings.only_transcription = true;
        let file = serde_json::to_value(&settings).unwrap();
        // It requires these fields and one of its three services.
        for field in ["micEnabled", "systemEnabled", "micDeviceId", "systemDeviceId", "antigravityPath", "pythonPath", "cudaLibPath"] {
            assert!(file.get(field).is_some(), "{field}");
        }
        assert_eq!(file["provider"], "claude", "при «Никто» в файле остаётся последний сервис");
    }
    #[test]
    fn legacy_settings_receive_visible_protected_window_defaults() {
        let settings = Settings::defaults(Path::new("C:/test"));
        let mut legacy = serde_json::to_value(&settings).unwrap();
        legacy.as_object_mut().unwrap().remove("hideFromCapture");
        legacy.as_object_mut().unwrap().remove("windowOpacity");
        legacy.as_object_mut().unwrap().remove("claudePath");
        legacy.as_object_mut().unwrap().remove("claudeModel");
        let restored: Settings = serde_json::from_value(legacy).unwrap();
        assert_eq!(restored.hide_from_capture, cfg!(windows));
        assert_eq!(restored.window_opacity, 100);
        assert_eq!(restored.python_path, settings.python_path);
        assert_eq!(restored.claude_path, settings.claude_path);
        assert_eq!(restored.claude_model, None);
        assert!(restored.validate().is_ok());
    }
    #[test]
    fn settings_from_before_translation_open_and_translate_with_the_answer_models() {
        let mut settings = Settings::defaults(Path::new("C:/test"));
        settings.claude_model = Some("claude-answers".into());
        let mut legacy = serde_json::to_value(&settings).unwrap();
        for key in ["chatgptTranslationModel", "antigravityTranslationModel", "claudeTranslationModel"] {
            assert!(legacy.as_object_mut().unwrap().remove(key).is_some(), "{key}");
        }
        let restored = Settings::load(&serde_json::to_vec(&legacy).unwrap()).expect("старый файл настроек читается");
        assert_eq!(restored.claude_model.as_deref(), Some("claude-answers"));
        assert_eq!((restored.chatgpt_translation_model, restored.antigravity_translation_model, restored.claude_translation_model), (None, None, None));
    }
    #[test]
    fn window_opacity_is_validated_without_silent_clamping() {
        let mut settings = Settings::defaults(Path::new("C:/test"));
        for value in [0, 29, 101, 255] { settings.window_opacity = value; assert!(settings.validate().is_err()); }
        for value in [30, 75, 100] { settings.window_opacity = value; assert!(settings.validate().is_ok()); }
    }
    #[test]
    fn a_new_request_keeps_a_listening_warning_and_clears_other_errors() {
        let mut state = AppState::new(Settings::defaults(Path::new("C:/test")));
        state.error = Some("Запрос не завершён".into());
        state.clear_error_for_request();
        assert_eq!(state.error, None);
        state.warn_listening("Распознавание не успевает: часть речи пропущена".into());
        state.clear_error_for_request();
        assert_eq!(state.error.as_deref(), Some("Распознавание не успевает: часть речи пропущена"));
        state.error = Some("Подключи ChatGPT и подтверди лимит подписки".into());
        state.clear_error_for_request();
        assert_eq!(state.error, None, "another message took the bar");
        assert!(serde_json::to_value(&state).unwrap().get("listeningWarning").is_none());
    }
    #[test]
    fn a_save_that_works_again_takes_back_only_its_own_warning() {
        let mut state = AppState::new(Settings::defaults(Path::new("C:/test")));
        let warning = "Не удалось сохранить комнату: Диск заполнен. Запись продолжается, сохраню вместе со следующей фразой.";
        state.warn_listening(warning.into());
        state.withdraw_listening_warning(warning);
        assert_eq!(state.error, None);
        state.warn_listening(warning.into());
        state.warn_listening("Распознавание не успевает: часть речи пропущена".into());
        state.withdraw_listening_warning(warning);
        assert_eq!(state.error.as_deref(), Some("Распознавание не успевает: часть речи пропущена"), "the bar shows another message");
    }
    #[test]
    fn why_listening_stopped_stays_in_the_red_bar_through_the_next_request() {
        let mut state = AppState::new(Settings::defaults(Path::new("C:/test")));
        state.listening = true;
        state.listening_ended("Расшифровка прервалась".into(), Some(crate::listening::RECOGNITION_LOST.into()));
        assert_eq!((state.listening, state.audio_status.as_str()), (false, "Расшифровка прервалась"));
        state.clear_error_for_request();
        assert_eq!(state.error.as_deref(), Some("Слушание остановлено: распознавание перестало работать."));
    }
    #[test]
    fn a_failed_start_is_told_by_the_card_alone() {
        let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
        let card = Card::StartFailed { reason: "Распознавание не ответило вовремя.".into(), remedy: None };
        assert!(serde_json::to_value(&view).unwrap()["recognition"].is_null());
        view.recognition_starts();
        assert_eq!(view.recognition, None, "при обычном запуске карточка не мелькает");
        view.recognition_failed(card.clone());
        assert_eq!((view.audio_ready, view.error.clone(), view.recognition.clone()), (false, None, Some(card)));
        assert_eq!(serde_json::to_value(&view).unwrap()["recognition"]["stage"], "startFailed");
        view.recognition_starts();
        assert_eq!(view.recognition, Some(Card::Starting));
        assert_eq!(view.audio_status, "Готовлю Whisper…", "the old failure is no longer told");
        view.recognition_ready("small", None);
        assert_eq!((view.audio_ready, view.recognition.clone()), (true, None));
        // A new start of what works shows no card either.
        view.recognition_starts();
        assert_eq!((view.audio_ready, view.recognition.clone()), (false, None));
    }
    #[test]
    fn recognition_starts_anew_by_itself_only_between_talks() {
        let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
        view.recognition_ready("small", None);
        view.listening = true;
        assert!(!view.recognition_may_restart() && view.audio_ready);
        view.listening = false;
        assert!(view.recognition_may_restart() && !view.audio_ready, "listening must not begin before the new start");
    }
    #[test]
    fn a_failed_start_takes_the_notice_about_the_processor_back_and_no_other_error() {
        let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
        let card = Card::StartFailed { reason: "Распознавание не ответило вовремя.".into(), remedy: None };
        view.recognition_ready("small", Some(format!("{} Библиотеки NVIDIA не найдены в папке C:/test.", crate::transcription::PROCESSOR_NOTICE)));
        view.recognition_failed(card.clone());
        assert_eq!(view.error, None);
        view.error = Some("Не удалось войти в Claude".into());
        view.recognition_failed(card);
        assert_eq!(view.error.as_deref(), Some("Не удалось войти в Claude"));
    }
    #[test]
    fn recognition_without_the_graphics_card_says_so_until_the_folder_is_fixed() {
        let mut state = AppState::new(Settings::defaults(Path::new("C:/test")));
        let notice = format!("{} Библиотеки NVIDIA не найдены в папке C:/test.", crate::transcription::PROCESSOR_NOTICE);
        state.recognition_ready("small", Some(notice.clone()));
        assert!(state.audio_ready);
        assert_eq!(state.audio_status, "Распознавание готово · модель small · на процессоре");
        assert_eq!(state.error.as_deref(), Some(notice.as_str()));
        // The user points to the right folder, and the next start uses the graphics card.
        state.recognition_ready("small", None);
        assert_eq!(state.audio_status, "Распознавание готово · модель small");
        assert_eq!(state.error, None);
    }
    #[test]
    fn a_start_on_the_graphics_card_keeps_other_errors_on_screen() {
        let mut state = AppState::new(Settings::defaults(Path::new("C:/test")));
        state.error = Some("Не удалось войти в Claude".into());
        state.recognition_ready("small", None);
        assert_eq!(state.error.as_deref(), Some("Не удалось войти в Claude"));
    }
    #[test]
    fn automatic_device_selection_uses_defaults_and_disabled_sources_stay_off() {
        let mut state = AppState::new(Settings::defaults(Path::new("C:/test")));
        use crate::audio::Endpoint;
        state.devices.default_microphone_id = Some("mic-default".into());
        state.devices.default_system_id = Some("system-default".into());
        // Windows follows the system choice while listening. Elsewhere the default is read at the start.
        let automatic = |default: &str| if cfg!(windows) { Endpoint::Auto } else { Endpoint::Fixed(default.into()) };
        assert_eq!(state.selected_devices().ok(), Some((Some(automatic("mic-default")), Some(automatic("system-default")))));
        state.settings.mic_enabled = false;
        assert_eq!(state.selected_devices().ok(), Some((None, Some(automatic("system-default")))));
        state.settings.system_device_id = Some("pinned".into());
        assert_eq!(state.selected_devices().unwrap().1, Some(Endpoint::Fixed("pinned".into())));
        state.settings.mic_enabled = true;
        state.settings.mic_device_id = Some("my-microphone".into());
        assert_eq!(state.selected_devices().unwrap().0, Some(Endpoint::Fixed("my-microphone".into())));
        state.settings.mic_enabled = false;
        state.settings.system_enabled = false;
        assert!(state.selected_devices().is_err());
    }
    #[test]
    fn devices_frozen_by_older_versions_return_to_automatic_once() {
        let mut legacy = serde_json::to_value(Settings::defaults(Path::new("C:/test"))).unwrap();
        let fields = legacy.as_object_mut().unwrap();
        fields.remove("deviceChoiceVersion");
        fields.insert("micDeviceId".into(), "old-microphone".into());
        fields.insert("systemDeviceId".into(), "old-headphones".into());
        let restored = Settings::load(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert_eq!((restored.mic_device_id, restored.system_device_id), (None, None));
        // A device chosen in this version survives the next start.
        let mut chosen = Settings::defaults(Path::new("C:/test"));
        chosen.system_device_id = Some("my-speakers".into());
        let reopened = Settings::load(&serde_json::to_vec(&chosen).unwrap()).unwrap();
        assert_eq!(reopened.system_device_id.as_deref(), Some("my-speakers"));
        assert!(Settings::load(b"not json").is_none());
    }
    #[test]
    fn recognition_model_and_hint_are_validated() {
        let mut settings = Settings::defaults(Path::new("C:/test"));
        settings.whisper_hint = "SSR, метатеги, спринт".into();
        settings.whisper_model = "large-v3-turbo".into();
        assert!(settings.validate().is_ok());
        settings.whisper_hint = "я".repeat(401);
        assert!(settings.validate().is_err());
        settings.whisper_hint.clear();
        for model in ["", "  ", "small\nlarge"] { settings.whisper_model = model.into(); assert!(settings.validate().is_err(), "{model:?}"); }
    }
    #[cfg(windows)]
    #[test]
    fn windows_starts_with_the_built_in_python_and_without_a_graphics_card() {
        let settings = Settings::defaults(Path::new("C:/test"));
        assert_eq!((settings.python_path.as_str(), settings.cuda_lib_path.as_str()), ("auto", "auto"));
        assert!(settings.validate().is_ok());
    }
    #[cfg(windows)]
    #[test]
    fn only_paths_the_app_wrote_itself_give_way() {
        const PYTHON: &str = r"C:\Python314\python.exe";
        const NVIDIA: &str = r"D:\work\identityproxy-feasibility-check/whisper/cuda-libs"; // the app mixed the slashes
        let after = |python: &str, nvidia: &str, there: bool| {
            let mut settings = Settings::defaults(Path::new("C:/test"));
            (settings.python_path, settings.cuda_lib_path) = (python.into(), nvidia.into());
            let changed = settings.forget_old_paths(|_| there, |_| there);
            (changed, settings.python_path, settings.cuda_lib_path)
        };
        assert_eq!(after(PYTHON, NVIDIA, false), (true, "auto".into(), "auto".into()));
        assert_eq!(after(PYTHON, NVIDIA, true), (false, PYTHON.into(), NVIDIA.into()));
        // One of the two is enough to save the file.
        assert_eq!(after(PYTHON, r"D:\nvidia", false), (true, "auto".into(), r"D:\nvidia".into()));
        assert_eq!(after(r"D:\my\python.exe", NVIDIA, false), (true, r"D:\my\python.exe".into(), "auto".into()));
        let own = (r"D:\my\python.exe", r"D:\nvidia");
        assert_eq!(after(own.0, own.1, false), (false, own.0.into(), own.1.into()));
        assert!(!after("auto", "auto", false).0);
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_keeps_its_paths_whatever_lies_behind_them() {
        let mut settings = Settings::defaults(Path::new("/test"));
        let before = settings.python_path.clone();
        assert!(before.ends_with(".local/share/while-we-talk/whisper/bin/python"), "{before}");
        assert!(!settings.forget_old_paths(|_| false, |_| false));
        assert_eq!((settings.python_path, settings.cuda_lib_path), (before, String::new()));
    }
    #[cfg(windows)]
    #[test]
    fn version_0_10_0_reads_the_new_file() {
        let file = serde_json::to_value(Settings::defaults(Path::new("C:/test"))).unwrap();
        // An empty path makes it drop every setting.
        for field in ["pythonPath", "cudaLibPath", "antigravityPath", "claudePath"] {
            assert!(file[field].as_str().is_some_and(|path| !path.is_empty()), "{field}");
        }
    }
    #[test]
    fn the_device_list_shows_what_the_automatic_choice_uses() {
        use crate::audio::{AudioDevice, DeviceCatalog};
        let device = |id: &str, is_default| AudioDevice { id: id.into(), name: id.to_uppercase(), is_default };
        let devices = Devices::from(DeviceCatalog {
            microphones: vec![device("headset", true), device("laptop", false)], loopbacks: vec![device("speakers", false), device("headphones", true)],
            preferred_microphone: Some("laptop".into()), skipped_microphone: Some("HEADSET".into()) });
        assert_eq!(devices.default_microphone_id.as_deref(), Some("laptop"));
        assert_eq!(devices.default_system_id.as_deref(), Some("headphones"));
        assert_eq!(devices.skipped_microphone.as_deref(), Some("HEADSET"));
        assert_eq!(devices.system.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["SPEAKERS", "HEADPHONES"]);
        // Without a preference (other systems) the automatic choice is the system default.
        let plain = Devices::from(DeviceCatalog { microphones: vec![device("usb", false), device("laptop", true)], ..Default::default() });
        assert_eq!(plain.default_microphone_id.as_deref(), Some("laptop"));
    }
    #[test]
    fn the_window_state_starts_with_an_empty_preparation() {
        let state = serde_json::to_value(AppState::new(Settings::defaults(Path::new("C:/test")))).unwrap();
        assert_eq!(state["roomPrep"], serde_json::json!({"goal":"","context":"","answerStyle":"","terms":""}));
    }
    #[test]
    fn preparation_limits_count_letters_and_refuse_control_characters() {
        let prep = |goal: &str, context: &str, style: &str| RoomPrep { goal: goal.into(), context: context.into(), answer_style: style.into(), ..Default::default() };
        assert!(prep(&"🙂".repeat(500), &"я".repeat(8000), &"a".repeat(2000)).validate().is_ok());
        assert!(prep("Цель\nвторая строка\tи табуляция\r\n", "", "").validate().is_ok());
        assert_eq!(prep(&"я".repeat(501), "", "").validate().unwrap_err(), "Цель должна быть не длиннее 500 знаков");
        assert_eq!(prep("", &"я".repeat(8001), "").validate().unwrap_err(), "Контекст должен быть не длиннее 8 000 знаков");
        assert_eq!(prep("", "", &"я".repeat(2001)).validate().unwrap_err(), "Указания «Как отвечать» должны быть не длиннее 2 000 знаков");
        for text in ["a\0b", "a\u{7}b", "a\u{1b}b", "a\u{c}b"] {
            for bad in [prep(text, "", ""), prep("", text, ""), prep("", "", text)] {
                assert_eq!(bad.validate().unwrap_err(), "Подготовка не должна содержать управляющие символы");
            }
        }
    }
    #[test]
    fn a_preparation_of_spaces_is_empty() {
        assert!(RoomPrep::default().is_empty());
        assert!(RoomPrep { goal: "  ".into(), context: "\n\t".into(), ..Default::default() }.is_empty());
        assert!(!RoomPrep { answer_style: "Коротко".into(), ..Default::default() }.is_empty());
    }
    #[test]
    fn the_preparation_reads_and_writes_the_window_names() {
        let prep: RoomPrep = serde_json::from_str(r#"{"goal":"Цель","answerStyle":"Коротко"}"#).unwrap();
        assert_eq!(prep, RoomPrep { goal: "Цель".into(), answer_style: "Коротко".into(), ..Default::default() });
        assert_eq!(serde_json::to_value(&prep).unwrap(), serde_json::json!({"goal":"Цель","context":"","answerStyle":"Коротко","terms":""}));
    }
    #[test]
    fn the_terms_of_a_room_are_limited_and_checked_like_the_rest_of_its_preparation() {
        let terms = |text: &str| RoomPrep { terms: text.into(), ..Default::default() };
        assert!(terms(&"🙂".repeat(400)).validate().is_ok());
        assert!(terms("Kafka, Redis\nИванов\tПетров").validate().is_ok());
        assert_eq!(terms(&"я".repeat(401)).validate().unwrap_err(), "Имена и термины должны быть не длиннее 400 знаков");
        assert_eq!(terms("a\u{7}b").validate().unwrap_err(), "Подготовка не должна содержать управляющие символы");
    }
    #[test]
    fn a_room_saved_before_the_terms_existed_opens_with_none() {
        let prep: RoomPrep = serde_json::from_str(r#"{"goal":"Цель","context":"","answerStyle":""}"#).unwrap();
        assert_eq!(prep.terms, "");
        assert_eq!(serde_json::to_value(RoomPrep { terms: "Kafka".into(), ..Default::default() }).unwrap()["terms"], "Kafka");
    }
    #[test]
    fn the_terms_are_for_the_recogniser_and_leave_the_preparation_empty_for_the_model() {
        assert!(RoomPrep { terms: "Kafka".into(), ..Default::default() }.is_empty());
    }
    #[test]
    fn the_recogniser_hears_the_terms_of_the_room_first_and_each_term_once() {
        assert_eq!(recognition_hint("Kafka, Redis\nИванов", "SSR, redis, спринт"), "Kafka, Redis, Иванов, SSR, спринт");
        assert_eq!(recognition_hint("", " SSR, метатеги "), "SSR, метатеги");
        assert_eq!(recognition_hint("Kafka", ""), "Kafka");
        assert_eq!(recognition_hint(" ,\n, \r\n", " , "), "");
        assert_eq!(recognition_hint("Entity\u{7}Framework,\tgRPC", ""), "Entity Framework, gRPC");
        assert_eq!(recognition_hint("Разговор про SSR и метатеги", ""), "Разговор про SSR и метатеги");
    }
    #[test]
    fn a_list_longer_than_its_limit_is_cut_before_it_reaches_the_recogniser() {
        // A room file is not checked when it is read. Edited by hand, it must not grow the request to the
        // recogniser past what its worker accepts: 400 letters of each list, a comma and a space between them.
        let hint = recognition_hint(&"я".repeat(5000), &"ё".repeat(5000));
        assert_eq!((hint.chars().count(), hint.chars().filter(|c| *c == 'я').count(), hint.chars().filter(|c| *c == 'ё').count()), (802, 400, 400));
    }
}
