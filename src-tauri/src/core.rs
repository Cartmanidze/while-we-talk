use serde::{Deserialize, Serialize, Serializer};
use std::{collections::{BTreeMap, VecDeque}, path::Path, sync::LazyLock, time::{Duration, Instant}};
use crate::providers::{api::Connection, ProviderId};
use crate::recognition::Card;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub mic_enabled: bool,
    pub system_enabled: bool,
    pub mic_device_id: Option<String>,
    pub system_device_id: Option<String>,
    /// The service that answers. With `only_transcription` nobody does, and this stays the last one.
    pub provider: String,
    /// Nobody answers or sums up. Nobody translates either, unless a service is chosen for that alone.
    #[serde(default)]
    pub only_transcription: bool,
    pub antigravity_path: String,
    #[serde(default = "default_claude_path")]
    pub claude_path: String,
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
    /// The service that translates speech when it is not simply the one that answers, or `NOBODY_TRANSLATES`.
    /// None: the one that answers.
    #[serde(default)]
    pub translation_provider: Option<String>,
    #[serde(default = "default_hide_from_capture")]
    pub hide_from_capture: bool,
    #[serde(default = "default_window_opacity")]
    pub window_opacity: u8,
    /// A short press of Ctrl or Alt on its own asks for an answer.
    #[serde(default = "default_lone_keys")]
    pub lone_keys: bool,
    /// The answer is in a window of its own.
    #[serde(default)]
    pub answer_out: bool,
    /// Where that window stood last. None: it has never been open.
    #[serde(default)]
    pub answer_place: Option<crate::answer_window::Place>,
    /// Names and terms the recogniser should expect, as the user would write them.
    #[serde(default)]
    pub whisper_hint: String,
    /// 0 in files written before devices followed the system on their own.
    #[serde(default)]
    pub device_choice_version: u8,
    /// The services by a key. They have a file of their own (`Store`), and the window changes them only by commands.
    #[serde(skip_deserializing, serialize_with = "for_the_window")]
    pub connections: Vec<Connection>,
}

/// A connection as the window sees it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConnectionView<'a> {
    #[serde(flatten)]
    connection: &'a Connection,
    code: ProviderId,
    /// Who answers, how and where.
    about: String,
    /// The service has a page about the keys and the spending.
    page: bool,
    /// The model is at home: nothing is paid for, and the conversation goes nowhere.
    near: bool,
}
fn for_the_window<S: Serializer>(connections: &[Connection], to: S) -> Result<S::Ok, S::Error> {
    to.collect_seq(connections.iter().map(|connection| ConnectionView {
        connection,
        code: ProviderId::Api(connection.id),
        about: connection.about(),
        page: connection.service().is_some_and(|service| service.page.is_some()),
        near: connection.near(),
    }))
}

/// Stands in the file until the person chooses.
const FIRST_SERVICE: ProviderId = ProviderId::Chatgpt;
/// Stands in `Settings::translation_provider` when the service chosen for translation is gone: nobody translates until
/// the person chooses again.
const NOBODY_TRANSLATES: &str = "nobody";
const DEVICE_CHOICE_VERSION: u8 = 1;
const MAX_HINT_CHARS: usize = 400;

fn default_hide_from_capture() -> bool { cfg!(windows) }
fn default_window_opacity() -> u8 { 100 }
fn default_lone_keys() -> bool { true }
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
            provider: FIRST_SERVICE.code(), only_transcription: false,
            #[cfg(windows)]
            antigravity_path: workspace.join("identityproxy-prototype/vendor/antigravity/agy.exe").to_string_lossy().into(),
            #[cfg(target_os = "linux")]
            antigravity_path: linux_cli("agy"),
            claude_path: default_claude_path(),
            chatgpt_model: None, antigravity_model: None, claude_model: None,
            chatgpt_translation_model: None, antigravity_translation_model: None, claude_translation_model: None,
            translation_provider: None,
            hide_from_capture: default_hide_from_capture(), window_opacity: 100,
            lone_keys: default_lone_keys(), answer_out: false, answer_place: None,
            whisper_hint: String::new(),
            device_choice_version: DEVICE_CHOICE_VERSION,
            connections: Vec::new(),
        }
    }
    /// All services, in the order of the window.
    pub fn services(&self) -> Vec<ProviderId> {
        ProviderId::SUBSCRIPTIONS.into_iter().chain(self.connections.iter().map(|known| ProviderId::Api(known.id))).collect()
    }
    /// Whether there is such a service. A connection may have gone.
    pub fn has(&self, provider: ProviderId) -> bool { self.services().contains(&provider) }
    /// The service that answers or answered last. None: it is there no more.
    pub fn last_service(&self) -> Option<ProviderId> { ProviderId::parse(&self.provider).filter(|provider| self.has(*provider)) }
    /// The service chosen for translation alone. None: there is none, or it is there no more.
    pub fn own_translator(&self) -> Option<ProviderId> {
        self.translation_provider.as_deref().and_then(ProviderId::parse).filter(|provider| self.has(*provider))
    }
    /// `None` for a subscription and for a connection that is gone.
    pub fn connection(&self, provider: ProviderId) -> Option<&Connection> {
        self.connections.iter().find(|known| ProviderId::Api(known.id) == provider)
    }
    pub fn connection_mut(&mut self, provider: ProviderId) -> Option<&mut Connection> {
        self.connections.iter_mut().find(|known| ProviderId::Api(known.id) == provider)
    }
    /// What the person calls a service.
    pub fn title_of(&self, provider: ProviderId) -> String {
        match provider {
            ProviderId::Chatgpt => "ChatGPT".into(),
            ProviderId::Antigravity => "Antigravity".into(),
            ProviderId::Claude => "Claude Code".into(),
            ProviderId::Api(_) => self.connection(provider).map_or("Подключение по API".into(), |known| known.name.clone()),
        }
    }
    /// The settings the app starts with. `saved`: the settings file, if there is one; without it a new person starts
    /// with transcription only. `chatgpt_registered`: OpenAI knows the app on this computer. A file from before this
    /// choice existed may name ChatGPT without it: nobody could sign in then, so no model was in use here.
    pub fn at_start(saved: Option<&[u8]>, workspace: &Path, chatgpt_registered: bool, connections: Vec<Connection>) -> Self {
        let Some((bytes, mut settings)) = saved.and_then(|bytes| Some((bytes, Self::load(bytes, connections.clone())?))) else {
            return Self { only_transcription: true, connections, ..Self::defaults(workspace) };
        };
        let has_the_choice = serde_json::from_slice::<serde_json::Value>(bytes).is_ok_and(|file| file.get("onlyTranscription").is_some());
        if !has_the_choice && settings.provider == "chatgpt" && !chatgpt_registered { settings.only_transcription = true; }
        settings
    }
    /// Reads a settings file. Invalid content yields None, so the caller starts from defaults. A service this version
    /// does not know, or a connection that is gone, costs only the choice: nobody answers until the person chooses again.
    pub fn load(bytes: &[u8], connections: Vec<Connection>) -> Option<Self> {
        let mut settings = Self { connections, ..serde_json::from_slice(bytes).ok()? };
        settings.forget_gone();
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
    /// A service that is there no more neither answers nor translates, and no other one takes its place: it may cost money.
    /// Its code goes too. Once the list of the connections is lost, their numbers start anew, and a new connection with
    /// the old number would get the work of the lost one.
    pub fn forget_gone(&mut self) {
        if self.last_service().is_none() {
            self.provider = FIRST_SERVICE.code();
            self.only_transcription = true;
        }
        if self.translation_provider.is_some() && self.own_translator().is_none() {
            self.translation_provider = Some(NOBODY_TRANSLATES.into());
        }
    }
    /// What goes into the settings file. Versions up to 0.11.0 do not open a file without the paths of recognition, so it
    /// has the ones that name the parts of the app. This version reads none of them.
    pub fn to_file(&self) -> serde_json::Result<Vec<u8>> {
        let mut file = serde_json::to_value(self)?;
        if let Some(fields) = file.as_object_mut() { fields.remove("connections"); }
        #[cfg(windows)]
        let python = "auto";
        #[cfg(target_os = "linux")]
        let python = crate::recognition::linux_python().to_string_lossy().into_owned();
        file["pythonPath"] = python.into();
        file["cudaLibPath"] = "auto".into();
        serde_json::to_vec_pretty(&file)
    }
    pub fn validate(&self) -> Result<(), String> {
        if !(30..=100).contains(&self.window_opacity) {
            return Err("Непрозрачность окна должна быть от 30 до 100%".into());
        }
        if self.last_service().is_none() {
            return Err("Неизвестный сервис".into());
        }
        for path in [&self.antigravity_path, &self.claude_path] {
            if path.is_empty() || path.len() > 4000 || path.contains('\0') {
                return Err("Проверь пути к программам в настройках".into());
            }
        }
        if self.whisper_hint.chars().count() > MAX_HINT_CHARS || self.whisper_hint.contains('\0') {
            return Err(format!("Подсказка для распознавания должна быть не длиннее {MAX_HINT_CHARS} символов"));
        }
        Ok(())
    }
}

/// An earlier version ran recognition with what the person had set up by hand: their own Python or libraries of NVIDIA, or
/// a model this version does not start. `saved`: the settings file.
pub fn recognition_by_hand(saved: &[u8]) -> bool {
    let Ok(file) = serde_json::from_slice::<serde_json::Value>(saved) else { return false; };
    let value = |name: &str| file[name].as_str().unwrap_or("auto");
    // Versions before 0.11.0 wrote paths of their own there, whether anything lay there or not.
    let own = |name: &str| value(name) != "auto" && Path::new(value(name)).exists();
    own("pythonPath") || own("cudaLibPath") || !["auto", "small"].contains(&value("whisperModel"))
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UiModel {
    pub id: String, pub name: String, pub context_window: Option<usize>,
    /// Whether it takes screenshots. None: nobody has told.
    #[serde(skip)]
    pub pictures: Option<bool>,
}
impl From<crate::providers::ModelOption> for UiModel {
    fn from(model: crate::providers::ModelOption) -> Self {
        Self { id: model.id, name: model.name, context_window: model.context_window, pictures: model.pictures }
    }
}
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
    /// How the tokens of its last model are counted, once the service has told.
    #[serde(skip)]
    pub density: Option<crate::providers::Density>,
}
impl ProviderState {
    pub fn model(&self) -> Option<&UiModel> { self.models.iter().find(|model| Some(&model.id) == self.selected_model.as_ref()) }
}
/// The cards of all services. The window finds each by its code.
#[derive(Clone, Debug, Serialize, Default)]
pub struct ProviderStates {
    pub chatgpt: ProviderState, pub antigravity: ProviderState, pub claude: ProviderState,
    #[serde(flatten)]
    by_key: BTreeMap<ProviderId, ProviderState>,
    /// Takes what still comes for a connection that is gone. Nobody reads it.
    #[serde(skip)]
    nowhere: ProviderState,
}
impl ProviderStates {
    /// A connection gets its card. The subscriptions have theirs.
    pub fn add(&mut self, provider: ProviderId) {
        if let ProviderId::Api(_) = provider { self.by_key.entry(provider).or_default(); }
    }
    pub fn remove(&mut self, provider: ProviderId) { self.by_key.remove(&provider); }
    pub fn of(&self, provider: ProviderId) -> &ProviderState {
        static NOBODY: LazyLock<ProviderState> = LazyLock::new(ProviderState::default);
        match provider {
            ProviderId::Chatgpt => &self.chatgpt,
            ProviderId::Antigravity => &self.antigravity,
            ProviderId::Claude => &self.claude,
            ProviderId::Api(_) => self.by_key.get(&provider).unwrap_or(&NOBODY),
        }
    }
    pub fn of_mut(&mut self, provider: ProviderId) -> &mut ProviderState {
        match provider {
            ProviderId::Chatgpt => &mut self.chatgpt,
            ProviderId::Antigravity => &mut self.antigravity,
            ProviderId::Claude => &mut self.claude,
            ProviderId::Api(_) => self.by_key.get_mut(&provider).unwrap_or_else(|| {
                self.nowhere = ProviderState::default();
                &mut self.nowhere
            }),
        }
    }
}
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
    /// What the model did not see, in words for the person. None: it saw the whole conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_out: Option<String>,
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
    /// When a phrase began, or a note or a screenshot was made: a phrase whose text comes later finds its place by it.
    /// Known only while the room stays open. An answer has none.
    #[serde(skip)]
    pub began: Option<Instant>,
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
    /// The number a person tells in a report.
    pub version: &'static str,
    /// Why recognition does not work yet and what to do about it. None: no card.
    pub recognition: Option<Card>,
    /// What there is to say about Turbo. `Backend::snapshot` puts it here anew for every look at the state.
    pub turbo: Option<crate::turbo::View>,
    /// How far it is with a newer version of the app. Put here for every look at the state too.
    pub update: crate::update::View,
    /// What each source listens to while a capture runs, or what it is waiting for.
    pub microphone_status: Option<String>,
    pub system_output_status: Option<String>,
    pub menu_request_id: u64, pub hotkey_error: Option<String>,
    /// The window with the answer asked for the models. A new number is a new request, as with the menu.
    pub models_request_id: u64,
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
        let mut providers = ProviderStates::default();
        for provider in settings.services() { providers.add(provider); }
        Self { listening: false, audio_ready: false, audio_status: STARTING.into(), recognition: None, turbo: None, update: crate::update::View::default(),
            busy: false, providers, settings, devices: Devices::default(),
            levels: Levels::default(), transcript: vec![], answer: AnswerState::default(), error: None,
            rooms: vec![], active_room_id: None, room_title: String::new(), room_summary: String::new(),
            summary_stale: false, summary_busy: false, history_total: 0, history_limit: 200,
            room_recoveries: vec![], recovery_notice: None,
            focus_entry_id: None,
            window_appearance_applied: false,
            platform: std::env::consts::OS,
            version: env!("CARGO_PKG_VERSION"),
            microphone_status: None, system_output_status: None,
            menu_request_id: 0, hotkey_error: None, models_request_id: 0,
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
        self.recognition = Some(card);
    }
    /// Recognition has started. `name`: of its model, for people.
    pub fn recognition_ready(&mut self, name: &str) {
        self.audio_ready = true;
        self.recognition = None;
        self.audio_status = format!("Распознавание готово · {name}");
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
    pub fn add_utterance(&mut self, source: &str, text: &str, when: Instant) -> bool {
        if !["microphone", "system", "user"].contains(&source) || text.trim().is_empty() { return false; }
        // A matching transcript can be another speaker answering. The echo check needs
        // the original sound and runs before recognition, never on a room's text.
        self.insert(source, text, Some(when), 0);
        true
    }
    /// A phrase of speech that `began` then, decoded in `language`. Returns the id of the new entry; None for an empty
    /// phrase, a source that is not speech. Only a phrase in Russian or English
    /// can wait for a translation. The first `settled` entries keep their places.
    pub fn add_speech(&mut self, source: &str, text: &str, language: &str, awaiting_translation: bool, began: Instant, settled: usize) -> Option<String> {
        if !["microphone", "system"].contains(&source) || text.trim().is_empty() { return None; }
        let known = ["ru", "en"].contains(&language);
        let entry = self.insert(source, text, Some(began), settled);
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
        if !text.trim().is_empty() { self.insert("assistant", text, None, 0); }
    }
    /// A screenshot `taken` then, whose picture is already saved under `image`. It goes last, and a phrase finds its place
    /// by the moment it was taken.
    pub fn add_screenshot(&mut self, image: &str, taken: Instant) {
        self.insert("screenshot", SCREENSHOT_TEXT, Some(taken), self.entries.len()).image = Some(image.into());
    }
    fn fresh_id(&mut self)->String {
        loop {
            self.next_id=self.next_id.checked_add(1).unwrap_or(1);
            let id=self.next_id.to_string();
            if self.used_ids.insert(id.clone()){return id;}
        }
    }
    /// Adds an entry to the end or, when others that began later came before it, above them: a phrase gets its text only
    /// after its pause, and the other source may have said something shorter meanwhile. It never goes above an answer, which
    /// has not seen it, above an entry from the file or among the first `settled` entries.
    fn insert(&mut self, source: &str, text: &str, began: Option<Instant>, settled: usize) -> &mut TranscriptEntry {
        let later = began.map_or(0, |began| self.entries.iter().skip(settled).rev()
            .take_while(|entry| entry.began.is_some_and(|other| other > began)).count());
        let place = self.entries.len() - later;
        let at = chrono::Utc::now() - began.map_or(Duration::ZERO, |began| began.elapsed());
        let entry = TranscriptEntry { id: self.fresh_id(), source: source.into(), text: text.to_owned(), at: at.to_rfc3339(), began, ..Default::default() };
        self.entries.insert(place, entry);
        &mut self.entries[place]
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
    fn connection(id: u32) -> Connection {
        Connection { id, service: "deepseek".into(), name: "DeepSeek".into(), keyed: true, ..Default::default() }.settled()
    }
    #[test]
    fn the_window_gets_a_card_for_each_connection() {
        let (first, second) = (ProviderId::Api(3), ProviderId::Api(12));
        let mut view = AppState::new(Settings { connections: vec![connection(3), connection(12)], ..Settings::defaults(Path::new("C:/test")) });
        view.settings.connection_mut(second).unwrap().name = "DeepSeek 2".into();
        assert_eq!(view.settings.services(), [ProviderId::Claude, ProviderId::Chatgpt, ProviderId::Antigravity, first, second], "в порядке окна");
        view.providers.of_mut(second).status = "Проверяю".into();
        let sent = serde_json::to_value(&view).unwrap();
        for (code, status) in [("chatgpt", ""), ("antigravity", ""), ("claude", ""), ("api-3", ""), ("api-12", "Проверяю")] {
            assert_eq!(sent["providers"][code]["status"], status, "{code}");
        }
        let told = &sent["settings"]["connections"][1];
        assert_eq!((&told["code"], &told["name"], &told["about"], &told["page"], &told["near"], &told["keyed"]),
            (&"api-12".into(), &"DeepSeek 2".into(), &"DeepSeek, OpenAI Chat Completions, api.deepseek.com".into(), &true.into(), &false.into(), &true.into()));
        assert_eq!([ProviderId::Claude, first, second].map(|provider| view.settings.title_of(provider)), ["Claude Code", "DeepSeek", "DeepSeek 2"]);
    }
    #[test]
    fn the_card_of_a_connection_that_is_gone_keeps_nothing() {
        let gone = ProviderId::Api(3);
        let mut providers = ProviderStates::default();
        providers.add(gone);
        providers.of_mut(gone).loading = true;
        assert!(providers.of(gone).loading);
        providers.remove(gone);
        let before = serde_json::to_value(&providers).unwrap();
        providers.of_mut(gone).status = "Поздний ответ".into();
        assert_eq!([providers.of(gone).status.clone(), providers.of_mut(gone).status.clone()], ["", ""]);
        assert_eq!(serde_json::to_value(&providers).unwrap(), before);
    }
    #[test]
    fn the_settings_file_knows_nothing_of_connections() {
        let mut settings = Settings { connections: vec![connection(3)], provider: "api-3".into(), ..Settings::defaults(Path::new("C:/test")) };
        assert!(settings.validate().is_ok());
        let file = settings.to_file().unwrap();
        assert!(!String::from_utf8(file.clone()).unwrap().to_lowercase().contains("connections"));
        let start = |connections| Settings::at_start(Some(&file), Path::new("C:/test"), true, connections);
        let same = start(vec![connection(3)]);
        assert_eq!((same.provider.as_str(), same.only_transcription, same.connections.len()), ("api-3", false, 1));
        // The connection is gone, or an earlier version reads the file.
        for left in [vec![], vec![connection(4)]] {
            let settings = start(left.clone());
            assert_eq!((settings.provider.as_str(), settings.only_transcription, settings.connections), ("chatgpt", true, left));
        }
        assert_eq!(Settings::at_start(None, Path::new("C:/test"), true, vec![connection(3)]).connections.len(), 1);
        // The form of the settings sends back all that it was shown, and does not decide who is connected.
        assert_eq!(serde_json::from_value::<Settings>(serde_json::to_value(&settings).unwrap()).unwrap().connections, []);
        settings.connections.clear();
        assert!(settings.validate().is_err());
    }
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
        c.add_screenshot("0123456789abcdef0123456789abcdef.png", Instant::now());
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
    fn texts(c: &Conversation) -> Vec<String> { c.entries().into_iter().map(|entry| entry.text).collect() }
    #[test]
    fn a_phrase_stands_where_it_began_however_late_its_text_comes() {
        let (mut c, now) = (Conversation::default(), Instant::now());
        let ago = |seconds| now - Duration::from_secs(seconds);
        c.add_speech("system", "Начало", "ru", false, ago(20), 0).unwrap();
        // Short replies end, and get their text, before the long phrase they were said over.
        c.add_speech("microphone", "Угу", "ru", false, ago(8), 0).unwrap();
        c.add_speech("microphone", "Понятно", "ru", false, ago(3), 0).unwrap();
        let long = c.add_speech("system", "A long question", "en", true, ago(15), 0).unwrap();
        assert_eq!(texts(&c), ["Начало", "A long question", "Угу", "Понятно"]);
        let entries = c.entries();
        assert_eq!((&entries[1].id, entries[1].language.as_deref(), entries[1].awaiting_translation), (&long, Some("en"), true));
        assert!([0, 2, 3].iter().all(|&other| entries[other].language.as_deref() == Some("ru") && !entries[other].awaiting_translation));
        // The time beside a phrase is the time it began, so the times go in order too.
        let times: Vec<_> = entries.iter().map(|entry| chrono::DateTime::parse_from_rfc3339(&entry.at).unwrap().timestamp_millis()).collect();
        for (pair, seconds) in times.windows(2).zip([5, 7, 5]) {
            assert!((pair[1] - pair[0] - seconds * 1000).abs() < 500, "{times:?}");
        }
        assert!((chrono::Utc::now().timestamp_millis() - times[3] - 3000).abs() < 500, "{times:?}");
    }
    #[test]
    fn phrases_that_began_together_stand_in_the_order_they_came() {
        let (mut c, now) = (Conversation::default(), Instant::now());
        for text in ["Первая", "Вторая"] { c.add_speech("system", text, "ru", false, now, 0).unwrap(); }
        assert_eq!(texts(&c), ["Первая", "Вторая"]);
    }
    #[test]
    fn a_phrase_never_goes_above_an_answer_that_has_not_seen_it() {
        let (mut c, now) = (Conversation::default(), Instant::now());
        let at = |seconds| now + Duration::from_secs(seconds);
        c.add_speech("microphone", "Угу", "ru", false, at(5), 0).unwrap();
        c.add_answer("Ответ");
        c.add_speech("microphone", "Понятно", "ru", false, at(9), 0).unwrap();
        c.add_speech("system", "Длинный вопрос", "ru", false, at(0), 0).unwrap();
        assert_eq!(texts(&c), ["Угу", "Ответ", "Длинный вопрос", "Понятно"]);
    }
    #[test]
    fn a_phrase_stands_above_or_below_a_screenshot_by_the_moment_it_was_taken() {
        let (mut c, now) = (Conversation::default(), Instant::now());
        let ago = |seconds| now - Duration::from_secs(seconds);
        // The picture took a while to save, and the second phrase began meanwhile.
        c.add_screenshot("0123456789abcdef0123456789abcdef.png", ago(5));
        c.add_speech("system", "Что тут не так?", "ru", false, ago(4), 0).unwrap();
        c.add_speech("system", "Смотри на экран", "ru", false, ago(6), 0).unwrap();
        assert_eq!(texts(&c), ["Смотри на экран", "Снимок экрана", "Что тут не так?"]);
        assert_eq!(c.entries().iter().map(|entry| entry.image.is_some()).collect::<Vec<_>>(), [false, true, false]);
    }
    #[test]
    fn a_phrase_never_goes_among_the_entries_of_the_file() {
        let now = Instant::now();
        let mut before = Conversation::default();
        before.add_speech("system", "Вчера", "ru", false, now + Duration::from_secs(5), 0).unwrap();
        let file = serde_json::to_string(&before.entries()).unwrap();
        let mut c = Conversation::from_entries(serde_json::from_str(&file).unwrap());
        c.add_speech("microphone", "Сегодня", "ru", false, now, 0).unwrap();
        assert_eq!(texts(&c), ["Вчера", "Сегодня"]);
    }
    #[test]
    fn speech_keeps_its_language_and_its_mark_for_translation() {
        let mut c = Conversation::default(); let now = Instant::now();
        let id = c.add_speech("system", "Hello", "en", true, now, 0).unwrap();
        let entry = c.entries()[0].clone();
        assert_eq!((entry.id, entry.language.as_deref(), entry.awaiting_translation), (id, Some("en"), true));
        // Only speech waits for a translation, and only in a language there is a translation for.
        assert_eq!(c.add_speech("user", "Hello", "en", true, now, 0), None);
        let unknown = c.add_speech("microphone", "Bonjour", "fr", true, now, 0).unwrap();
        let entry = c.entries().into_iter().find(|entry| entry.id == unknown).unwrap();
        assert_eq!((entry.language, entry.awaiting_translation), (None, false));
        assert_eq!(c.entries().len(), 2);
    }
    #[test]
    fn matching_replies_have_independent_translation_ids() {
        let mut c = Conversation::default(); let now = Instant::now();
        assert!(c.add_speech("microphone", "Hello there", "en", true, now, 0).is_some());
        assert!(c.add_speech("system", "Hello there", "en", true, now + Duration::from_secs(1), 0).is_some());
        let entries = c.entries();
        assert_eq!(entries.len(), 2);
        assert_ne!(entries[0].id, entries[1].id);
        assert!(entries.iter().all(|entry| entry.awaiting_translation));
    }
    #[test]
    fn a_translation_replaces_the_mark_only_on_a_waiting_phrase() {
        let mut c = Conversation::default();
        let id = c.add_speech("system", "Sister", "en", true, Instant::now(), 0).unwrap();
        assert!(c.set_translation(&id, "Сестра"));
        let entry = c.entries()[0].clone();
        assert_eq!((entry.translation.as_deref(), entry.awaiting_translation), (Some("Сестра"), false));
        assert!(!c.set_translation(&id, "Другой перевод"));
        assert_eq!(c.entries()[0].translation.as_deref(), Some("Сестра"));
        assert!(!c.set_translation("404", "Нет"));
        let skipped = c.add_speech("system", "Brother", "en", true, Instant::now(), 0).unwrap();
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
            let settings = Settings::at_start(saved, Path::new("C:/test"), true, vec![]);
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
            let settings = Settings::at_start(Some(file.to_string().as_bytes()), Path::new("C:/test"), registered, vec![]);
            assert_eq!((settings.provider.as_str(), settings.only_transcription, settings.claude_model.as_deref()), (provider, nobody, Some("sonnet")), "{provider}");
        }
    }
    #[test]
    fn a_choice_of_chatgpt_outlives_its_registration() {
        // OpenAI refused the registration: the app waits for a new sign-in, as before the restart.
        let file = serde_json::to_vec(&Settings::defaults(Path::new("C:/test"))).unwrap();
        let settings = Settings::at_start(Some(&file), Path::new("C:/test"), false, vec![]);
        assert_eq!((settings.provider.as_str(), settings.only_transcription), ("chatgpt", false));
    }
    #[test]
    fn an_unknown_service_keeps_the_other_settings() {
        let mut file = serde_json::to_value(Settings::defaults(Path::new("C:/test"))).unwrap();
        file["provider"] = "own-model".into();
        file["whisperHint"] = "Омск".into();
        let settings = Settings::at_start(Some(file.to_string().as_bytes()), Path::new("C:/test"), true, vec![]);
        assert_eq!((settings.only_transcription, settings.whisper_hint.as_str()), (true, "Омск"));
        assert!(settings.validate().is_ok(), "в файл уходит известный сервис");
    }
    #[test]
    fn earlier_versions_read_the_new_file() {
        let mut settings = Settings::defaults(Path::new("C:/test"));
        settings.provider = "claude".into();
        settings.only_transcription = true;
        let file: serde_json::Value = serde_json::from_slice(&settings.to_file().unwrap()).unwrap();
        // They require these fields and one of the three services. An empty path makes them drop every setting.
        for field in ["micEnabled", "systemEnabled", "micDeviceId", "systemDeviceId"] { assert!(file.get(field).is_some(), "{field}"); }
        for field in ["pythonPath", "cudaLibPath", "antigravityPath", "claudePath"] {
            assert!(file[field].as_str().is_some_and(|path| !path.is_empty()), "{field}");
        }
        assert_eq!(file["provider"], "claude", "при \"Никто\" в файле остаётся последний сервис");
        // 0.11.0 goes on with what the app or the command of Linux has brought.
        let python = file["pythonPath"].as_str().unwrap();
        if cfg!(windows) { assert_eq!(python, "auto"); } else { assert!(python.ends_with(".local/share/while-we-talk/whisper/bin/python"), "{python}"); }
        assert_eq!((&file["cudaLibPath"], file.get("whisperModel")), (&"auto".into(), None));
    }
    #[test]
    fn paths_and_a_model_of_an_earlier_version_cost_no_other_setting() {
        let mut file: serde_json::Value = serde_json::from_slice(&Settings::defaults(Path::new("C:/test")).to_file().unwrap()).unwrap();
        file["whisperHint"] = "Омск".into();
        file["windowOpacity"] = 70.into();
        for (python, nvidia, model) in [("D:/my/python.exe", "D:/nvidia", "large-v3"), ("", "", ""), ("auto", "auto", "auto")] {
            (file["pythonPath"], file["cudaLibPath"], file["whisperModel"]) = (python.into(), nvidia.into(), model.into());
            let settings = Settings::at_start(Some(file.to_string().as_bytes()), Path::new("C:/other"), true, vec![]);
            assert_eq!((settings.whisper_hint.as_str(), settings.window_opacity, settings.only_transcription), ("Омск", 70, false), "{model}");
        }
    }
    #[test]
    fn the_window_gets_no_paths_of_recognition() {
        let shown = serde_json::to_value(Settings::defaults(Path::new("C:/test"))).unwrap();
        for field in ["pythonPath", "cudaLibPath", "whisperModel"] { assert_eq!(shown.get(field), None, "{field}"); }
        // And it sends none back.
        assert!(serde_json::from_value::<Settings>(shown).unwrap().validate().is_ok());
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
        let restored = Settings::load(&serde_json::to_vec(&legacy).unwrap(), vec![]).expect("старый файл настроек читается");
        assert_eq!(restored.claude_model.as_deref(), Some("claude-answers"));
        assert_eq!((restored.chatgpt_translation_model, restored.antigravity_translation_model, restored.claude_translation_model), (None, None, None));
    }
    #[test]
    fn settings_of_0_14_0_translate_with_the_service_that_answers() {
        let mut file = serde_json::to_value(Settings::defaults(Path::new("C:/test"))).unwrap();
        assert!(file.as_object_mut().unwrap().remove("translationProvider").is_some(), "поле видно окну");
        let settings = Settings::load(file.to_string().as_bytes(), vec![]).expect("файл 0.14.0 читается");
        assert_eq!((settings.translation_provider.as_deref(), settings.own_translator()), (None, None));
    }
    #[test]
    fn a_translator_of_its_own_outlives_a_restart_and_nobody_takes_its_place() {
        let at_home = || vec![Connection { id: 1, name: "Дома".into(), ..Default::default() }];
        let mut settings = Settings { connections: at_home(), provider: "claude".into(), whisper_hint: "Омск".into(), ..Settings::defaults(Path::new("C:/test")) };
        for (chosen, kept, translator) in [
            (None, None, None),
            (Some("claude"), Some("claude"), Some(ProviderId::Claude)),
            (Some("api-1"), Some("api-1"), Some(ProviderId::Api(1))),
            // Gone, unknown to this version, or nobody already. The one that answers may cost money, so it does not step in.
            (Some("api-7"), Some("nobody"), None),
            (Some("future-ai"), Some("nobody"), None),
            (Some("nobody"), Some("nobody"), None),
        ] {
            settings.translation_provider = chosen.map(Into::into);
            let restored = Settings::load(&settings.to_file().unwrap(), at_home()).expect("файл читается");
            assert_eq!((restored.translation_provider.as_deref(), restored.own_translator()), (kept, translator), "{chosen:?}");
            assert_eq!((restored.provider.as_str(), restored.only_transcription, restored.whisper_hint.as_str()), ("claude", false, "Омск"));
        }
    }
    #[test]
    fn settings_of_0_12_0_open_with_the_two_keys_on_and_the_answer_in_the_main_window() {
        let mut file = serde_json::to_value(Settings::defaults(Path::new("C:/test"))).unwrap();
        for key in ["loneKeys", "answerOut", "answerPlace"] { assert!(file.as_object_mut().unwrap().remove(key).is_some(), "{key}"); }
        let settings = Settings::load(file.to_string().as_bytes(), vec![]).expect("файл 0.12.0 читается");
        assert_eq!((settings.lone_keys, settings.answer_out, settings.answer_place), (true, false, None));
    }
    #[test]
    fn the_answer_window_and_the_switch_of_the_keys_outlive_a_restart() {
        let mut settings = Settings::defaults(Path::new("C:/test"));
        let place = crate::answer_window::Place { x: -1200, y: 40, width: 900, height: 180 };
        (settings.lone_keys, settings.answer_out, settings.answer_place) = (false, true, Some(place));
        let restored = Settings::load(&settings.to_file().unwrap(), vec![]).unwrap();
        assert_eq!((restored.lone_keys, restored.answer_out, restored.answer_place), (false, true, Some(place)));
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
        view.recognition_ready("модель Turbo");
        assert_eq!((view.audio_ready, view.recognition.clone()), (true, None));
        assert_eq!(view.audio_status, "Распознавание готово · модель Turbo");
        // A new start of what works shows no card either.
        view.recognition_starts();
        assert_eq!((view.audio_ready, view.recognition.clone()), (false, None));
    }
    #[test]
    fn recognition_starts_anew_by_itself_only_between_talks() {
        let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
        view.recognition_ready("обычная модель");
        view.listening = true;
        assert!(!view.recognition_may_restart() && view.audio_ready);
        view.listening = false;
        assert!(view.recognition_may_restart() && !view.audio_ready, "listening must not begin before the new start");
    }
    #[test]
    fn a_start_of_recognition_leaves_other_errors_on_the_screen() {
        let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
        view.error = Some("Не удалось войти в Claude".into());
        view.recognition_failed(Card::StartFailed { reason: "Распознавание не ответило вовремя.".into(), remedy: None });
        assert_eq!(view.error.as_deref(), Some("Не удалось войти в Claude"));
        view.recognition_ready("обычная модель");
        assert_eq!(view.error.as_deref(), Some("Не удалось войти в Claude"));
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
        let restored = Settings::load(&serde_json::to_vec(&legacy).unwrap(), vec![]).unwrap();
        assert_eq!((restored.mic_device_id, restored.system_device_id), (None, None));
        // A device chosen in this version survives the next start.
        let mut chosen = Settings::defaults(Path::new("C:/test"));
        chosen.system_device_id = Some("my-speakers".into());
        let reopened = Settings::load(&serde_json::to_vec(&chosen).unwrap(), vec![]).unwrap();
        assert_eq!(reopened.system_device_id.as_deref(), Some("my-speakers"));
        assert!(Settings::load(b"not json", vec![]).is_none());
    }
    #[test]
    fn the_terms_for_recognition_have_a_limit() {
        let mut settings = Settings::defaults(Path::new("C:/test"));
        settings.whisper_hint = "SSR, метатеги, спринт".into();
        assert!(settings.validate().is_ok());
        settings.whisper_hint = "я".repeat(401);
        assert!(settings.validate().is_err());
    }
    #[test]
    fn whoever_set_recognition_up_by_hand_is_told_from_a_new_person() {
        let there = std::env::current_exe().unwrap();
        let there = there.to_str().unwrap();
        let by_hand = |python: &str, nvidia: &str, model: serde_json::Value| recognition_by_hand(
            &serde_json::to_vec(&serde_json::json!({"pythonPath": python, "cudaLibPath": nvidia, "whisperModel": model})).unwrap());
        assert!(by_hand(there, "auto", "auto".into()) && by_hand("auto", there, "auto".into()));
        for model in ["medium", "large-v3-turbo", "D:/models/mine"] { assert!(by_hand("auto", "auto", model.into()), "{model}"); }
        // Versions before 0.11.0 wrote paths of their own there, and nothing lay there. `small` is found as before.
        for python in ["auto", "", "C:/nowhere/python.exe"] {
            for model in ["auto".into(), "small".into(), serde_json::Value::Null] { assert!(!by_hand(python, "C:/nowhere/cuda", model), "{python}"); }
        }
        for file in [&b"{}"[..], b"not json"] { assert!(!recognition_by_hand(file)); }
        assert!(!recognition_by_hand(&Settings::defaults(Path::new("C:/test")).to_file().unwrap()) || cfg!(target_os = "linux"));
    }
    #[test]
    fn the_paths_of_the_other_programs_are_checked() {
        for path in ["", "a\0b"] {
            for change in [|settings: &mut Settings, path| settings.antigravity_path = path, |settings: &mut Settings, path| settings.claude_path = path] {
                let mut settings = Settings::defaults(Path::new("C:/test"));
                change(&mut settings, path.to_owned());
                assert_eq!(settings.validate().unwrap_err(), "Проверь пути к программам в настройках", "{path:?}");
            }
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
    /// The installer and the program take their numbers from different files.
    #[test]
    fn the_window_knows_the_version_the_installer_has() {
        let installer: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let state = serde_json::to_value(AppState::new(Settings::defaults(Path::new("C:/test")))).unwrap();
        assert!(installer["version"].is_string());
        assert_eq!(state["version"], installer["version"]);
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
