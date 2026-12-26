use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

#[path = "providers/antigravity.rs"]
mod antigravity;
#[path = "providers/api.rs"]
pub mod api;
#[path = "providers/chatgpt.rs"]
mod chatgpt;
#[path = "providers/chatgpt_login.rs"]
mod chatgpt_login;
#[path = "providers/claude.rs"]
mod claude;
#[path = "providers/failure.rs"]
mod failure;
#[cfg(test)]
#[path = "providers/fake_openai.rs"]
mod fake_openai;
#[path = "providers/secret_file.rs"]
mod secret_file;

/// Makes a program of `sh` for the tests. Another process writes the file: while it is open here, a program that a test beside
/// starts would get it open as well, and Linux does not run a file that is open for writing.
#[cfg(all(test, unix))]
fn test_program(path: &std::path::Path, script: &str) {
    use std::io::Write;
    let mut writer = std::process::Command::new("sh")
        .args(["-c", r#"cat > "$0" && chmod +x "$0""#])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    writer.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    assert!(writer.wait().unwrap().success());
}

pub use failure::{Failure, FailureKind};
use failure::{spawn_failure, OrUnavailable};

pub type EventSink = Arc<dyn Fn(ProviderEvent) + Send + Sync>;
pub type DeltaSink = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(try_from = "String", into = "String")]
pub enum ProviderId {
    Chatgpt,
    Antigravity,
    Claude,
    /// One of the connections by a key: its number.
    Api(u32),
}
impl ProviderId {
    /// The services that everybody has, in the order of the window.
    pub const SUBSCRIPTIONS: [Self; 3] = [Self::Claude, Self::Chatgpt, Self::Antigravity];

    /// What the window, the files and the journal call it.
    pub fn code(self) -> String {
        match self {
            Self::Chatgpt => "chatgpt".into(),
            Self::Antigravity => "antigravity".into(),
            Self::Claude => "claude".into(),
            Self::Api(id) => format!("api-{id}"),
        }
    }
    pub fn parse(code: &str) -> Option<Self> {
        let api = code.strip_prefix("api-").and_then(|id| id.parse().ok()).filter(|id| *id > 0).map(Self::Api);
        Self::SUBSCRIPTIONS.into_iter().chain(api).find(|known| known.code() == code)
    }
}
impl From<ProviderId> for String {
    fn from(provider: ProviderId) -> Self {
        provider.code()
    }
}
impl TryFrom<String> for ProviderId {
    type Error = &'static str;
    fn try_from(code: String) -> Result<Self, Self::Error> {
        Self::parse(&code).ok_or("Неизвестный сервис")
    }
}

#[derive(Clone)]
pub enum ProviderEvent {
    /// The page of a sign-in. Only the browser sees its address: it may name the account.
    AuthUrl { url: String },
    /// The service does not answer a request that is still going, and the request goes again by itself.
    Retrying { provider: ProviderId, reason: String },
    /// The request that went again got through: the service answers it.
    Resumed { provider: ProviderId },
    /// OpenAI was asked to renew the login of ChatGPT. No failure: it did.
    Renewed { took: Duration, failure: Option<Failure> },
}

impl std::fmt::Debug for ProviderEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AuthUrl { .. } => f.write_str("AuthUrl"),
            Self::Retrying { provider, reason } => write!(f, "Retrying {provider:?} {reason}"),
            Self::Resumed { provider } => write!(f, "Resumed {provider:?}"),
            Self::Renewed { took, failure } => write!(f, "Renewed {took:?} {failure:?}"),
        }
    }
}

/// Where the clients report what happens before a request ends. Set once; copies and new clients share it.
#[derive(Clone, Default)]
struct Events(Arc<std::sync::OnceLock<EventSink>>);
impl Events {
    fn set(&self, sink: EventSink) {
        let _ = self.0.set(sink);
    }
    fn send(&self, event: ProviderEvent) {
        if let Some(sink) = self.0.get() {
            sink(event);
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Answer {
    pub text: String,
    pub model: String,
    pub first_text_seconds: f64,
    pub total_seconds: f64,
    pub usage: Value,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelOption {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub context_window: Option<usize>,
    /// Whether it takes screenshots. `None`: nobody has told.
    #[serde(default)]
    pub pictures: Option<bool>,
}

/// What the app says while Claude Code reports Extra usage on.
pub const EXTRA_USAGE_ON: &str = "Включена доплата сверх подписки. Выключи Extra usage в настройках Claude и нажми «Проверить сейчас»";

/// Why Claude gets no requests while its paid use counts as on. `overage_seen`: because a request has already gone into it.
pub fn paid_use_text(overage_seen: bool) -> &'static str {
    if overage_seen { claude::OVERAGE_SEEN } else { EXTRA_USAGE_ON }
}

/// What Claude Code said about Extra usage, the paid use of Claude beyond the subscription.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ExtraUsage {
    /// Claude Code did not say: the person confirms by hand that it is off.
    #[default]
    Unknown,
    /// Off in the account: requests may go.
    Off,
    /// On in the account: no request goes until it is turned off.
    On,
}

/// The account of a login as the window shows it. `Debug` hides it: the address stays out of errors and the journal.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Account(pub String);
impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Account(…)")
    }
}

/// The words of a refusal for the limit of ChatGPT. The window puts the link to the limits next to them.
pub const CHATGPT_LIMIT: &str = "Достигнут лимит подписки ChatGPT или лимит приложения в её настройках";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Catalog {
    pub models: Vec<ModelOption>,
    pub selected: Option<String>,
    pub connected: bool,
    pub budget_confirmed: bool,
    #[serde(default)]
    pub extra_usage: ExtraUsage,
    /// Extra usage counts as on because a request has already gone into it. Only the person lifts that, with the checkbox.
    #[serde(default)]
    pub overage_seen: bool,
    /// What the person has to know about the login though nothing is wrong with the service.
    #[serde(default)]
    pub note: Option<String>,
    /// ChatGPT: OpenAI knows the app on this computer, for the account that signed in first.
    #[serde(default)]
    pub registered: bool,
    /// ChatGPT: the name of the app in the settings of the account.
    #[serde(default)]
    pub app_name: Option<String>,
    /// ChatGPT: whose login it is. Only while signed in.
    #[serde(default)]
    pub account: Option<Account>,
}

pub struct Providers {
    http: reqwest::Client,
    chatgpt: Mutex<chatgpt::ChatGpt>,
    /// The login that `chatgpt` and its clones share.
    login: chatgpt_login::LoginStore,
    antigravity: Mutex<antigravity::Antigravity>,
    claude: Mutex<claude::Claude>,
    /// The connections by a key. A client is cloned out of here before it is asked, so nobody waits for this table.
    apis: std::sync::Mutex<HashMap<u32, api::Api>>,
    net: api::Net,
    work_dir: PathBuf,
    events: Events,
    closed: AtomicBool,
}

impl Providers {
    pub fn new(
        registration_dir: PathBuf,
        agy_exe: PathBuf,
        work_dir: PathBuf,
        claude_exe: PathBuf,
    ) -> Result<Self, Failure> {
        let clock = Arc::new(|| chrono::Utc::now().timestamp());
        Self::build(registration_dir, agy_exe, work_dir, claude_exe, Default::default(), clock)
    }
    fn build(
        registration_dir: PathBuf,
        agy_exe: PathBuf,
        work_dir: PathBuf,
        claude_exe: PathBuf,
        openai: chatgpt_login::Endpoints,
        clock: chatgpt_login::Clock,
    ) -> Result<Self, Failure> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .user_agent("LocalSpeechAssistant/0.1")
            .build()
            .or_unavailable("Не удалось подготовить защищённое соединение")?;
        let events = Events::default();
        let mut claude = claude::Claude::new(claude_exe, work_dir.with_file_name("claude-work"));
        claude.events = events.clone();
        let login = chatgpt_login::LoginStore::new(registration_dir, http.clone(), openai, clock, events.clone());
        Ok(Self {
            http,
            chatgpt: Mutex::new(chatgpt::ChatGpt::new(login.clone())),
            login,
            antigravity: Mutex::new(antigravity::Antigravity::new(agy_exe, work_dir.clone())),
            claude: Mutex::new(claude),
            apis: Default::default(),
            net: api::Net::new().map_err(Failure::unavailable)?,
            work_dir,
            events,
            closed: AtomicBool::new(false),
        })
    }

    /// Where the services report what happens before a request ends. Only the first call counts.
    pub fn watch(&self, sink: EventSink) {
        self.events.set(sink);
    }

    /// Reads the login of ChatGPT from the last run. Only after the room store is open: a second copy of the app
    /// must not spend the same key.
    pub fn open_login(&self) {
        self.login.load();
    }
    /// How long until the login of ChatGPT is to be renewed ahead. `None`: there is nothing to renew.
    pub fn chatgpt_renewal_in(&self) -> Option<Duration> {
        self.login.renewal_in()
    }

    /// A new connection by a key, or another key or address in the place of the old ones. `key`: an error if it cannot be read.
    pub fn put_api(&self, connection: api::Connection, key: Result<String, String>) {
        self.take_api(api::Api::new(self.net.clone(), connection, key));
    }
    /// The same for a connection that has been tried already: it keeps what was learned on the way.
    pub fn take_api(&self, api: api::Api) {
        self.apis().insert(api.connection().id, api);
    }
    pub fn drop_api(&self, id: u32) {
        self.apis().remove(&id);
    }
    #[cfg(test)]
    pub fn set_api_net(&mut self, net: api::Net) {
        self.net = net;
    }
    /// How the connections by a key reach their services. A new one is tried the same way.
    pub fn api_net(&self) -> api::Net {
        self.net.clone()
    }
    fn apis(&self) -> std::sync::MutexGuard<'_, HashMap<u32, api::Api>> {
        self.apis.lock().unwrap_or_else(|broken| broken.into_inner())
    }
    pub fn api(&self, id: u32) -> Result<api::Api, Failure> {
        self.apis().get(&id).cloned().ok_or_else(|| Failure::refused(GONE))
    }

    /// Signs in through the browser: `emit` gets the page. The check after it loads the models.
    pub async fn connect_chatgpt(
        &self,
        emit: EventSink,
        another_account: bool,
        cancel: Arc<AtomicBool>,
    ) -> Result<(), Failure> {
        self.ensure_open()?;
        check_cancel(&cancel, &self.closed)?;
        let mut account = self.chatgpt.try_lock().map_err(|_| busy())?;
        account.connect(&self.http, emit, another_account, &cancel, &self.closed).await
    }
    /// Signs out here and at OpenAI. False: OpenAI did not confirm, and the catalog says so.
    pub async fn sign_out_chatgpt(&self) -> Result<bool, Failure> {
        self.ensure_open()?;
        self.login.sign_out().await
    }

    pub async fn confirm_budget(&self, percent: u8) -> Result<Catalog, Failure> {
        self.ensure_open()?;
        if percent == 0 || percent >= 100 {
            return Err(Failure::refused("Лимит приложения должен быть ниже 100%; подтверди его в ChatGPT"));
        }
        let account = self.chatgpt.try_lock().map_err(|_| busy())?;
        self.login.confirm_budget()?;
        Ok(account.catalog())
    }

    /// Checks the login and loads the models. A client taken for a moment, as a compression does, is waited for:
    /// "busy" would look like a refusal of the service. `by_hand`: the person asked for it, so a key that was refused is tried
    /// once more, and that is a question to a model.
    pub async fn refresh_models(&self, provider: ProviderId, by_hand: bool, cancel: Arc<AtomicBool>) -> Result<Catalog, Failure> {
        self.ensure_open()?;
        check_cancel(&cancel, &self.closed)?;
        match provider {
            ProviderId::Chatgpt => {
                let mut client = lock_unless_cancelled(&self.chatgpt, &cancel, &self.closed).await?;
                client.refresh(&self.http, &cancel, &self.closed).await
            }
            ProviderId::Antigravity => {
                let mut client = lock_unless_cancelled(&self.antigravity, &cancel, &self.closed).await?;
                client.refresh(&cancel, &self.closed).await
            }
            ProviderId::Claude => {
                let mut client = lock_unless_cancelled(&self.claude, &cancel, &self.closed).await?;
                client.refresh(&cancel, &self.closed).await
            }
            ProviderId::Api(id) => self.api(id)?.refresh(by_hand, &cancel, &self.closed).await,
        }
    }

    /// The model the person chose earlier: the checks select it, and no other instead of it.
    /// For the start of the app, before any request takes a client.
    pub fn remember_model(&self, provider: ProviderId, model: Option<String>) {
        match provider {
            ProviderId::Chatgpt => {
                if let Ok(mut client) = self.chatgpt.try_lock() {
                    client.saved = model;
                }
            }
            ProviderId::Antigravity => {
                if let Ok(mut client) = self.antigravity.try_lock() {
                    client.saved = model;
                }
            }
            ProviderId::Claude => {
                if let Ok(mut client) = self.claude.try_lock() {
                    client.saved = model;
                }
            }
            // Its model comes with the connection.
            ProviderId::Api(_) => {}
        }
    }

    pub async fn select_model(&self, provider: ProviderId, model: &str) -> Result<Catalog, Failure> {
        self.ensure_open()?;
        match provider {
            ProviderId::Chatgpt => self.chatgpt.try_lock().map_err(|_| busy())?.select(model),
            ProviderId::Antigravity => {
                self.antigravity
                    .try_lock()
                    .map_err(|_| busy())?
                    .select(model)
                    .await
            }
            ProviderId::Claude => self.claude.try_lock().map_err(|_| busy())?.select(model).await,
            ProviderId::Api(id) => self.api(id)?.select(model),
        }
    }

    /// `images` are screenshots: PNG files in base64. Only services that `accepts_images` take them.
    pub async fn answer(
        &self,
        provider: ProviderId,
        prompt: &str,
        images: &[String],
        on_delta: DeltaSink,
        cancel: Arc<AtomicBool>,
        think: bool,
    ) -> Result<Answer, Failure> {
        self.ensure_open()?;
        check_cancel(&cancel, &self.closed)?;
        if !images.is_empty() && !accepts_images(provider, None) {
            return Err(Failure::refused("Выбранный сервис не принимает изображения. Для снимков экрана выбери ChatGPT или Claude"));
        }
        match provider {
            ProviderId::Chatgpt => {
                let client = lock_unless_cancelled(&self.chatgpt, &cancel, &self.closed).await?;
                validate_prompt(prompt, selected_window(&client.listed))?;
                client
                    .answer(&self.http, prompt, images, on_delta, &cancel, &self.closed)
                    .await
            }
            ProviderId::Antigravity => {
                let mut client = self.antigravity.try_lock().map_err(|_| busy())?;
                validate_prompt(prompt, selected_window(&client.catalog))?;
                client.answer(prompt, on_delta, &cancel, &self.closed).await
            }
            ProviderId::Claude => {
                let mut client = lock_unless_cancelled(&self.claude, &cancel, &self.closed).await?;
                if let Some(refusal) = client.refusal() {
                    return Err(Failure::refused(refusal));
                }
                validate_prompt(prompt, selected_window(&client.catalog))?;
                client.answer(prompt, images, on_delta, &cancel, &self.closed, think).await
            }
            ProviderId::Api(id) => self.ask_api(id, None, chatgpt::ANSWER_INSTRUCTIONS, prompt, images, on_delta, &cancel).await,
        }
    }
    /// A question to a connection by a key. What is too long for its model does not go.
    #[allow(clippy::too_many_arguments)]
    async fn ask_api(&self, id: u32, model: Option<&str>, instructions: &str, prompt: &str, images: &[String], delta: DeltaSink, cancel: &AtomicBool) -> Result<Answer, Failure> {
        let api = self.api(id)?;
        let catalog = api.catalog();
        validate_prompt(prompt, window_of(&catalog, model.or(catalog.selected.as_deref())))?;
        api.ask(api::Question { model, instructions, prompt, images, delta }, cancel, &self.closed).await
    }

    /// One part of the history to compress, by the model for answers. Claude and ChatGPT compress on a copy of
    /// their client: the client is locked only to take the copy and, for Claude, to take back what the request changed,
    /// so an answer or a translation goes beside the compression. Antigravity takes one request at a time. Whether a connection
    /// by a key does, the caller knows.
    pub async fn compress(&self, provider: ProviderId, prompt: &str, cancel: Arc<AtomicBool>) -> Result<String, Failure> {
        self.ensure_open()?;
        check_cancel(&cancel, &self.closed)?;
        match provider {
            ProviderId::Chatgpt => {
                let copy = {
                    let client = lock_unless_cancelled(&self.chatgpt, &cancel, &self.closed).await?;
                    validate_prompt(prompt, selected_window(&client.listed))?;
                    client.clone()
                };
                copy.compress(&self.http, prompt, &cancel, &self.closed).await
            }
            ProviderId::Antigravity => {
                let mut client = self.antigravity.try_lock().map_err(|_| busy())?;
                client.dispose().await;
                validate_prompt(prompt, selected_window(&client.catalog))?;
                Ok(client.answer(prompt, no_delta(), &cancel, &self.closed).await?.text)
            }
            ProviderId::Claude => {
                let (mut copy, identity_then) = {
                    let client = lock_unless_cancelled(&self.claude, &cancel, &self.closed).await?;
                    if let Some(refusal) = client.refusal() {
                        return Err(Failure::refused(refusal));
                    }
                    validate_prompt(prompt, selected_window(&client.catalog))?;
                    client.detach()
                };
                let result = copy.compress(prompt, &cancel, &self.closed).await;
                // Even after a cancellation: a refusal and a learned window reach the client.
                self.claude.lock().await.take_back(copy, identity_then);
                result
            }
            ProviderId::Api(id) => Ok(self.ask_api(id, None, chatgpt::ANSWER_INSTRUCTIONS, prompt, &[], no_delta(), &cancel).await?.text),
        }
    }

    /// A translation: the same checks as an answer, and like an answer it waits for a busy client of Claude or ChatGPT
    /// until it is cancelled. It has its own `instructions` and `model` (None: the model for answers). Returns the model's text.
    pub async fn translate(
        &self,
        provider: ProviderId,
        model: Option<&str>,
        instructions: &str,
        prompt: &str,
        cancel: Arc<AtomicBool>,
    ) -> Result<String, Failure> {
        self.ensure_open()?;
        check_cancel(&cancel, &self.closed)?;
        match provider {
            ProviderId::Chatgpt => {
                let client = lock_unless_cancelled(&self.chatgpt, &cancel, &self.closed).await?;
                validate_prompt(prompt, selected_window(&client.listed))?;
                client.translate(&self.http, model, instructions, prompt, &cancel, &self.closed).await
            }
            ProviderId::Antigravity => {
                let mut client = self.antigravity.try_lock().map_err(|_| busy())?;
                validate_prompt(prompt, selected_window(&client.catalog))?;
                client.translate(model, instructions, prompt, &cancel, &self.closed).await
            }
            ProviderId::Claude => {
                let mut client = lock_unless_cancelled(&self.claude, &cancel, &self.closed).await?;
                if let Some(refusal) = client.refusal() {
                    return Err(Failure::refused(refusal));
                }
                validate_prompt(prompt, selected_window(&client.catalog))?;
                client.translate(model, instructions, prompt, &cancel, &self.closed).await
            }
            ProviderId::Api(id) => Ok(self.ask_api(id, model, instructions, prompt, &[], no_delta(), &cancel).await?.text),
        }
    }

    pub async fn reset_context(&self, provider: ProviderId) -> Result<(), Failure> {
        self.ensure_open()?;
        if provider == ProviderId::Antigravity {
            self.antigravity
                .try_lock()
                .map_err(|_| busy())?
                .dispose()
                .await;
        }
        Ok(())
    }

    /// Ends the requests and waits up to 30 seconds for a renewal of the login on its way: the key it brings is the only one.
    pub async fn shutdown(&self) {
        self.closed.store(true, Ordering::Release);
        tokio::join!(self.login.settle(), async {
            self.antigravity.lock().await.dispose().await;
            self.claude.lock().await.dispose().await;
        });
    }

    /// Only the sign-in. The check after it finds the models.
    pub async fn login_antigravity(&self, cancel: Arc<AtomicBool>) -> Result<(), Failure> {
        self.ensure_open()?;
        check_cancel(&cancel, &self.closed)?;
        self.antigravity.try_lock().map_err(|_| busy())?.login(&cancel, &self.closed).await
    }
    /// Only the sign-in. The check after it finds the account and its models.
    pub async fn login_claude(&self, cancel: Arc<AtomicBool>) -> Result<(), Failure> {
        self.ensure_open()?; check_cancel(&cancel, &self.closed)?;
        self.claude.try_lock().map_err(|_| busy())?.login(cancel, &self.closed).await
    }
    pub fn catalog_snapshot(&self, provider: ProviderId) -> Result<Catalog, Failure> {
        self.ensure_open()?;
        Ok(match provider {
            ProviderId::Chatgpt => self.chatgpt.try_lock().map_err(|_| busy())?.catalog(),
            ProviderId::Antigravity => self.antigravity.try_lock().map_err(|_| busy())?.catalog.clone(),
            ProviderId::Claude => self.claude.try_lock().map_err(|_| busy())?.catalog.clone(),
            ProviderId::Api(id) => self.api(id)?.catalog(),
        })
    }
    /// The catalog of `provider` once its client is free: a request still on its way finishes first.
    pub async fn settled_catalog(&self, provider: ProviderId) -> Result<Catalog, Failure> {
        self.ensure_open()?;
        Ok(match provider {
            ProviderId::Chatgpt => self.chatgpt.lock().await.catalog(),
            ProviderId::Antigravity => self.antigravity.lock().await.catalog.clone(),
            ProviderId::Claude => self.claude.lock().await.catalog.clone(),
            ProviderId::Api(id) => self.api(id)?.catalog(),
        })
    }
    /// The word of the person that paid use is off. The caller checks the login first: Claude Code may have news of its own.
    pub fn confirm_claude_subscription(&self) -> Result<Catalog, Failure> {
        self.ensure_open()?;
        self.claude.try_lock().map_err(|_| busy())?.confirm_subscription()
    }
    pub async fn configure_cli(&self, provider: ProviderId, executable: PathBuf) -> Result<(), Failure> {
        self.ensure_open()?;
        match provider {
            ProviderId::Antigravity => {
                let mut client = self.antigravity.try_lock().map_err(|_| busy())?;
                client.dispose().await;
                let mut new = antigravity::Antigravity::new(executable, self.work_dir.clone());
                new.saved = client.saved.take();
                *client = new;
            }
            ProviderId::Claude => {
                let mut client = self.claude.try_lock().map_err(|_| busy())?;
                client.dispose().await;
                let mut new = claude::Claude::new(executable, self.work_dir.with_file_name("claude-work"));
                new.events = self.events.clone();
                new.saved = client.saved.take();
                *client = new;
            }
            ProviderId::Chatgpt => return Err(Failure::refused("ChatGPT не использует путь к CLI")),
            ProviderId::Api(_) => return Err(Failure::refused("Подключение по API не использует путь к CLI")),
        }
        Ok(())
    }

    fn ensure_open(&self) -> Result<(), Failure> {
        if self.closed.load(Ordering::Acquire) {
            Err(Failure::new(FailureKind::Cancelled, "Приложение закрывается"))
        } else {
            Ok(())
        }
    }
}

/// What a request to a connection that the person has removed ends with. It is a refusal: after a cancellation a translation
/// would go again and again.
pub const GONE: &str = "Этого подключения больше нет";

fn busy() -> Failure {
    Failure::refused("Дождись окончания запроса или отмени его")
}

/// The client of a service once it is free, unless the request is cancelled or the connections close first.
async fn lock_unless_cancelled<'a, T>(mutex: &'a Mutex<T>, cancel: &AtomicBool, closed: &AtomicBool) -> Result<tokio::sync::MutexGuard<'a, T>, Failure> {
    tokio::select! {
        guard = mutex.lock() => Ok(guard),
        _ = cancelled(cancel, closed) => Err(Failure::cancelled()),
    }
}

/// The model chosen for translations is no longer in the service's catalog. Another one is never put in silently.
fn missing_translation_model(service: &str) -> Failure {
    Failure::refused(format!("Модель для перевода отсутствует в каталоге {service}. Выбери другую в окне «Модели»"))
}

/// A sink for a request whose text is only needed whole.
fn no_delta() -> DeltaSink {
    Arc::new(|_| {})
}

/// Whether a service shows screenshots to its model. The Antigravity CLI takes text only. `pictures`: what is known about the
/// model itself. While nothing is, it gets them.
pub fn accepts_images(provider: ProviderId, pictures: Option<bool>) -> bool {
    provider != ProviderId::Antigravity && pictures != Some(false)
}

/// How many tokens of a window a request may take: the rest is for the words of the service and for the answer.
/// Taken as bytes, it is the most careful measure: a token of text is never shorter than a byte.
pub fn input_budget(window: Option<usize>) -> usize {
    window.unwrap_or(65536).min(2_000_000) * 4 / 5
}
/// How many bytes of text make a token while the service has not told: fewer than in any usual text.
const USUAL_DENSITY: f64 = 2.0;
/// No text is counted as thinner than that, whatever the service told about the last one.
const MAX_DENSITY: f64 = 4.0;
/// Requests grow no longer with a better count: a longer one is slow and spends the limit.
const LONGEST_REQUEST: usize = 800_000;
/// In a shorter request the words of the service itself weigh too much to learn from it.
const LEARN_FROM: usize = 20_000;

/// How many bytes of text a request may carry beside its `pictures`. `density`: the bytes of a token, as `measured_density`
/// found them for this model. A model that has not told its window gets a byte for a token, and less after a refusal.
pub fn request_budget(window: Option<usize>, density: Option<f64>, pictures: usize) -> usize {
    let tokens = input_budget(window).saturating_sub(pictures * crate::screenshot::BUDGET_PER_PICTURE);
    let bytes = if window.is_some() { density.unwrap_or(USUAL_DENSITY) } else { density.unwrap_or(1.0).min(1.0) };
    ((tokens as f64 * bytes) as usize).min(tokens.max(LONGEST_REQUEST))
}
/// How many bytes of a request to count for a token of a model: what its service told.
#[derive(Clone, Debug, PartialEq)]
pub struct Density {
    pub model: String,
    pub bytes: f64,
    /// The service refused a request as too long: `bytes` is what helped, whatever the next ones tell.
    pub refused: bool,
}
/// The tokens of a request, as its service counted them. Claude Code counts apart what went into its cache and what came from there.
pub fn input_tokens(usage: &Value) -> u64 {
    ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"].iter().filter_map(|name| usage.get(name)?.as_u64()).sum()
}
/// How many bytes to count for a token from now on, by what the service told about a request of `bytes` bytes without
/// pictures: three quarters of what it was, since the next text may be denser. `None`: nothing to learn from.
pub fn measured_density(bytes: usize, usage: &Value) -> Option<f64> {
    let tokens = input_tokens(usage);
    (bytes >= LEARN_FROM && tokens > 0).then(|| (bytes as f64 / tokens as f64 * 0.75).clamp(1.0, MAX_DENSITY))
}
fn selected_window(catalog: &Catalog) -> Option<usize> {
    window_of(catalog, catalog.selected.as_deref())
}
fn window_of(catalog: &Catalog, model: Option<&str>) -> Option<usize> {
    catalog.models.iter().find(|known| Some(known.id.as_str()) == model)?.context_window
}
fn validate_prompt(prompt: &str, window: Option<usize>) -> Result<(), Failure> {
    if prompt.trim().is_empty() {
        return Err(Failure::refused("Вопрос пустой"));
    }
    if prompt.len() > request_budget(window, Some(MAX_DENSITY), 0) {
        return Err(Failure::too_long());
    }
    Ok(())
}

fn codex_context_window(model: &str) -> Option<usize> {
    let directory = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|p| PathBuf::from(p).join(".codex")))?;
    context_window_from_cache(&directory, model)
}
fn context_window_from_cache(directory: &std::path::Path, model: &str) -> Option<usize> {
    let data: Value =
        serde_json::from_slice(&std::fs::read(directory.join("models_cache.json")).ok()?).ok()?;
    let row = data
        .get("models")?
        .as_array()?
        .iter()
        .find(|r| r.get("slug").and_then(Value::as_str) == Some(model))?;
    // A Codex CLI override/max capacity does not prove that the subscription route enabled it.
    let base = row.get("context_window")?.as_u64()?;
    (base > 0).then_some(base.min(2_000_000) as usize)
}
fn check_cancel(cancel: &AtomicBool, closed: &AtomicBool) -> Result<(), Failure> {
    if cancel.load(Ordering::Acquire) || closed.load(Ordering::Acquire) {
        Err(Failure::cancelled())
    } else {
        Ok(())
    }
}
async fn cancelled(cancel: &AtomicBool, closed: &AtomicBool) {
    while check_cancel(cancel, closed).is_ok() {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}
/// Version 4.
fn random_uuid() -> String {
    let mut bytes: [u8; 16] = rand::random();
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}
/// Somebody else may hold the file for a moment, an antivirus for example.
fn read_file(file: &std::path::Path) -> std::io::Result<Vec<u8>> {
    const ATTEMPTS: usize = 5;
    for _ in 1..ATTEMPTS {
        match std::fs::read(file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(100)),
            read => return read,
        }
    }
    std::fs::read(file)
}
/// Writes a file of its own first, then puts it over the old one, so that no half of a record is left.
/// On Linux only its owner may open it, from the first byte on.
fn replace_file(file: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let temporary = file.with_file_name(format!("{name}.{:032x}.tmp", rand::random::<u128>()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options
        .open(&temporary)
        .and_then(|mut new| new.write_all(bytes).and_then(|()| new.sync_all()))
        .and_then(|()| std::fs::rename(&temporary, file));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:/-".contains(&c))
}
fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 300 && !name.chars().any(char::is_control)
}

fn chatgpt_models(data: &Value) -> Result<Vec<ModelOption>, String> {
    let rows = data
        .get("models")
        .and_then(Value::as_array)
        .ok_or("ChatGPT вернул неверный каталог моделей")?;
    if rows.len() > 2000 {
        return Err("Каталог моделей слишком большой".into());
    }
    let mut models = Vec::new();
    let mut seen = HashSet::new();
    for row in rows {
        if row.get("visibility").and_then(Value::as_str) != Some("list") {
            continue;
        }
        let id = row
            .get("slug")
            .and_then(Value::as_str)
            .ok_or("Неверный идентификатор модели")?;
        let name = row
            .get("display_name")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .trim();
        if !valid_id(id) || !valid_name(name) {
            return Err("Неверное описание модели ChatGPT".into());
        }
        if seen.insert(id.to_string()) {
            models.push(ModelOption {
                id: id.into(),
                name: name.into(),
                context_window: row
                    .get("context_window")
                    .and_then(Value::as_u64)
                    .filter(|n| (1..=2_000_000).contains(n))
                    .map(|n| n as usize)
                    .or_else(|| codex_context_window(id)),
                pictures: None,
            });
        }
    }
    Ok(models)
}

fn antigravity_models(data: &str) -> Result<Vec<ModelOption>, String> {
    if data.len() > 128000 {
        return Err("Каталог Antigravity слишком большой".into());
    }
    let mut models = Vec::new();
    let mut seen = HashSet::new();
    for line in data.lines().filter(|line| !line.trim().is_empty()) {
        let parts: Vec<_> = line.split('\t').collect();
        if parts.len() != 2 {
            return Err("Antigravity вернул неизвестный формат каталога".into());
        }
        let id = parts[0].trim();
        let name = parts[1].trim();
        if !valid_id(id) || !valid_name(name) {
            return Err("Неверное описание модели Antigravity".into());
        }
        if seen.insert(id.to_string()) {
            models.push(ModelOption {
                id: id.into(),
                name: name.into(),
                context_window: None,
                pictures: None,
            });
        }
    }
    Ok(models)
}

/// The models of a check. The model the person chose (`saved`) is selected, and without it in the list none is:
/// a model is never replaced silently. While nobody has chosen, it is the `usual` one, or the first of the list.
fn update_catalog(catalog: &mut Catalog, models: Vec<ModelOption>, saved: Option<&str>, usual: &str) {
    let found = |id: &str| models.iter().find(|item| item.id == id);
    let selected = match saved {
        Some(saved) => found(saved),
        None => found(usual).or_else(|| models.first()),
    };
    catalog.selected = selected.map(|item| item.id.clone());
    catalog.models = models;
}
fn select_catalog(catalog: &mut Catalog, model: &str) -> Result<(), Failure> {
    if !catalog.models.iter().any(|item| item.id == model) {
        return Err(Failure::refused("Модель отсутствует в доступном каталоге. Обнови список"));
    }
    catalog.selected = Some(model.into());
    Ok(())
}
/// The code of a sign-in and the id of the app it was given to. `client`: the id of a known registration.
/// `None`: a new one, so a real id has to come with the code.
fn validate_callback(target: &str, state: &str, client: Option<&str>) -> Result<(String, String), Failure> {
    let url = url::Url::parse(&format!("http://127.0.0.1{target}"))
        .or_unavailable("Не удалось прочитать ответ страницы входа")?;
    if url.path() != "/auth/callback" {
        return Err(Failure::unavailable("Страница входа вернула неожиданный адрес"));
    }
    let pairs: Vec<_> = url.query_pairs().collect();
    let states: Vec<_> = pairs.iter().filter(|(k, _)| k == "state").collect();
    if states.len() != 1 || states[0].1 != state {
        return Err(Failure::unavailable("Вход не относится к текущей попытке"));
    }
    if pairs.iter().any(|(k, _)| k == "error") {
        return Err(Failure::refused("Разрешение на вход не получено"));
    }
    let given: Vec<_> = pairs.iter().filter(|(k, _)| k == "client_id").map(|(_, id)| id.as_ref()).collect();
    let client = match (client, given.as_slice()) {
        (Some(known), []) => known,
        (Some(known), [id]) if *id == known => known,
        (Some(_), _) => return Err(Failure::unavailable("Идентификатор приложения изменился")),
        (None, [id]) if valid_id(id) && *id != chatgpt_login::NEW_CLIENT => id,
        (None, _) => return Err(Failure::unavailable("OpenAI не зарегистрировала приложение. Попробуй войти ещё раз")),
    };
    let codes: Vec<_> = pairs.iter().filter(|(k, _)| k == "code").collect();
    if codes.len() != 1 || codes[0].1.is_empty() || codes[0].1.len() > 8192 {
        return Err(Failure::unavailable("Не получен код входа"));
    }
    Ok((codes[0].1.to_string(), client.to_owned()))
}

#[derive(Default)]
struct ResponseAccumulator {
    pending: Vec<u8>,
    received: usize,
    text: String,
    completed: bool,
    usage: Value,
}
impl ResponseAccumulator {
    fn push(&mut self, chunk: &[u8]) -> Result<Vec<String>, Failure> {
        self.received += chunk.len();
        if self.received > 4_000_000 {
            return Err(Failure::refused("Ответ модели превысил допустимый размер"));
        }
        self.pending.extend_from_slice(chunk);
        let mut output = Vec::new();
        while !self.completed {
            let lf = self
                .pending
                .windows(2)
                .position(|part| part == b"\n\n")
                .map(|at| (at, 2));
            let crlf = self
                .pending
                .windows(4)
                .position(|part| part == b"\r\n\r\n")
                .map(|at| (at, 4));
            let Some((position, length)) = lf.into_iter().chain(crlf).min_by_key(|(at, _)| *at)
            else {
                break;
            };
            let block = String::from_utf8(self.pending.drain(..position).collect())
                .or_unavailable("Ответ содержит неверный UTF-8")?;
            self.pending.drain(..length);
            let data = block
                .lines()
                .filter_map(|line| line.strip_prefix("data:"))
                .map(str::trim_start)
                .collect::<Vec<_>>()
                .join("\n");
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            let event: Value =
                serde_json::from_str(&data).or_unavailable("Неверный формат потока ответа")?;
            match event.get("type").and_then(Value::as_str) {
                Some("response.output_text.delta") => {
                    let delta = event
                        .get("delta")
                        .and_then(Value::as_str)
                        .or_unavailable("Неверный фрагмент ответа")?;
                    self.text.push_str(delta);
                    if self.text.len() > 200000 {
                        return Err(Failure::refused("Ответ модели слишком длинный"));
                    }
                    if !delta.is_empty() {
                        output.push(delta.into());
                    }
                }
                Some("response.failed" | "response.incomplete" | "error") => {
                    return Err(stream_failure(&event))
                }
                Some("response.completed") => {
                    if event.pointer("/response/status").and_then(Value::as_str)
                        != Some("completed")
                    {
                        return Err(Failure::unavailable("Ответ не завершён"));
                    }
                    self.completed = true;
                    self.usage =
                        usage_numbers(event.pointer("/response/usage").unwrap_or(&Value::Null));
                }
                _ => {}
            }
        }
        if self.pending.len() > 1_000_000 {
            return Err(Failure::refused("Фрагмент ответа слишком большой"));
        }
        Ok(output)
    }
    fn finish(self) -> Result<(String, Value), Failure> {
        if !self.completed || self.text.trim().is_empty() {
            Err(Failure::unavailable("Поток оборвался без подтверждённого ответа"))
        } else {
            Ok((self.text, self.usage))
        }
    }
}

fn usage_numbers(value: &Value) -> Value {
    let mut output = serde_json::Map::new();
    if let Some(object) = value.as_object() {
        for (key, value) in object {
            if key.ends_with("_tokens") && value.is_number() {
                output.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(output)
}
/// Why an answer of ChatGPT broke off, by the event of its stream.
fn stream_failure(event: &Value) -> Failure {
    let places = ["/response/error/code", "/error/code", "/code", "/response/incomplete_details/reason"];
    let code = places.iter().find_map(|place| event.pointer(place)?.as_str()).unwrap_or_default();
    match code {
        "subscription_sharing_usage_limit_exceeded" => Failure::refused(CHATGPT_LIMIT),
        "subscription_sharing_usage_unavailable" => Failure::unavailable("Подписка ChatGPT сейчас недоступна"),
        failure::TOO_LONG => Failure::too_long(),
        _ if event["type"] == "response.incomplete" => Failure::refused("Модель остановилась раньше конца ответа: сработало ограничение OpenAI"),
        _ => Failure::unavailable("OpenAI прервала ответ. Попробуй ещё раз"),
    }
    .with_code(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_stopped_request_is_cancelled_and_a_busy_service_refuses() {
        let (yes, no) = (AtomicBool::new(true), AtomicBool::new(false));
        assert_eq!(check_cancel(&yes, &no).unwrap_err().kind, FailureKind::Cancelled);
        assert_eq!(check_cancel(&no, &yes).unwrap_err().kind, FailureKind::Cancelled);
        assert_eq!(busy().kind, FailureKind::Refused);
    }
    fn model(id: &str) -> ModelOption {
        ModelOption {
            id: id.into(),
            name: id.into(),
            context_window: None,
            pictures: None,
        }
    }

    #[test]
    fn known_small_context_window_is_never_inflated() {
        assert_eq!(input_budget(Some(4096)), 3276);
        let models=chatgpt_models(&json!({"models":[{"slug":"test-small-context","visibility":"list","context_window":4096}]})).unwrap();
        assert_eq!(models[0].context_window, Some(4096));
    }

    #[test]
    fn cli_configuration_never_expands_a_subscription_model_context() {
        let path = std::env::temp_dir().join(format!(
            "sobesednik-context-cache-{:032x}",
            rand::random::<u128>()
        ));
        std::fs::create_dir(&path).unwrap();
        std::fs::write(
            path.join("models_cache.json"),
            json!({"models":[
                {"slug":"wanted","context_window":272000,"max_context_window":872000},
                {"slug":"other","context_window":500000,"max_context_window":872000},
                {"slug":"small","context_window":4096,"max_context_window":872000}
            ]})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            path.join("config.toml"),
            "model = \"other\"\nmodel_context_window = 872000\n",
        )
        .unwrap();
        let actual = [
            context_window_from_cache(&path, "wanted"),
            context_window_from_cache(&path, "other"),
            context_window_from_cache(&path, "small"),
            context_window_from_cache(&path, "absent"),
        ];
        std::fs::remove_file(path.join("models_cache.json")).unwrap();
        std::fs::remove_file(path.join("config.toml")).unwrap();
        std::fs::remove_dir(path).unwrap();
        assert_eq!(actual, [Some(272000), Some(500000), Some(4096), None]);
    }

    #[test]
    fn long_context_uses_model_budget_instead_of_old_character_limit() {
        assert!(validate_prompt(&"я".repeat(30000), Some(272000)).is_ok());
        assert!(validate_prompt(&"я".repeat(30000), Some(8192)).is_err());
        assert!(validate_prompt("   ", Some(272000)).is_err());
        assert_eq!(input_budget(Some(872000)), 697600);
        assert!(input_budget(None) >= 32000);
    }

    /// A real conversation in Russian: at 220 278 bytes the app took it for too long, and it was 39 621 tokens.
    #[test]
    fn a_long_conversation_fits_a_window_it_takes_a_seventh_of() {
        let at_once = request_budget(Some(272_000), None, 0);
        assert_eq!(at_once, 435_200);
        assert!(at_once > 269_159, "и весь тот разговор до конца");
        let told = measured_density(220_278, &json!({"input_tokens": 39_621, "output_tokens": 150, "total_tokens": 39_771}));
        assert_eq!(request_budget(Some(272_000), told, 0), 800_000);
    }

    #[test]
    fn the_tokens_a_service_counted_tell_how_long_the_next_request_may_be() {
        let told = |bytes: usize, usage: Value| measured_density(bytes, &usage);
        // Three quarters of what was measured: the next text may be denser.
        assert_eq!(told(60_000, json!({"input_tokens": 20_000})), Some(2.25));
        // Claude Code counts apart what went into its cache and what came from there.
        assert_eq!(told(60_000, json!({"input_tokens": 2, "cache_creation_input_tokens": 14_998, "cache_read_input_tokens": 5_000})), Some(2.25));
        assert_eq!(told(60_000, json!({"input_tokens": 60_000})), Some(1.0), "меньше байта на токен не бывает");
        assert_eq!(told(60_000, json!({"input_tokens": 5_000})), Some(4.0), "следующий текст может быть плотнее");
        // In a short request the words of the service itself weigh too much.
        assert_eq!(told(19_999, json!({"input_tokens": 5_000})), None);
        for nothing in [json!({}), json!({"input_tokens": 0}), json!({"output_tokens": 900}), Value::Null] {
            assert_eq!(told(60_000, nothing), None);
        }
    }

    #[test]
    fn a_request_outgrows_neither_the_window_nor_the_longest_one() {
        assert_eq!(request_budget(Some(4096), None, 0), 6_552);
        // A window nobody named: a byte for a token, as before, whatever was measured.
        assert_eq!(request_budget(None, Some(4.0), 0), 52_428);
        // The longest request is the one a window of a million tokens has always had.
        assert_eq!(request_budget(Some(1_000_000), Some(4.0), 0), 800_000);
        assert_eq!(request_budget(Some(2_000_000), Some(4.0), 0), 1_600_000);
        // A picture takes tokens, not bytes.
        assert_eq!(request_budget(Some(272_000), None, 3), (217_600 - 9_000) * 2);
        assert_eq!(request_budget(None, None, 1), 49_428);
    }

    #[test]
    fn a_request_too_long_by_any_count_is_refused_in_plain_words() {
        assert!(validate_prompt(&"a".repeat(26_212), Some(8192)).is_ok());
        let refused = validate_prompt(&"a".repeat(26_213), Some(8192)).unwrap_err();
        assert!(refused.is_too_long() && refused.text.contains("Выбери модель с большим окном"), "{refused}");
    }

    #[tokio::test]
    async fn cancelled_login_does_not_read_registration_or_open_browser() {
        let providers = Providers::new(
            PathBuf::from("missing-test-registration"),
            PathBuf::from("missing-test-cli"),
            PathBuf::from("unused"),
            PathBuf::from("missing-test-claude"),
        )
        .unwrap();
        let emitted = Arc::new(AtomicBool::new(false));
        let flag = emitted.clone();
        let error = providers
            .connect_chatgpt(
                Arc::new(move |_| {
                    flag.store(true, Ordering::SeqCst);
                }),
                false,
                Arc::new(AtomicBool::new(true)),
            )
            .await
            .unwrap_err();
        assert_eq!(error.kind, FailureKind::Cancelled, "{error}");
        assert!(!emitted.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn antigravity_refuses_screenshots_before_starting() {
        let providers = Providers::new(PathBuf::new(), PathBuf::from("missing-test-cli"), PathBuf::new(), PathBuf::new()).unwrap();
        let error = providers
            .answer(ProviderId::Antigravity, "Вопрос", &["AAAA".into()], Arc::new(|_| {}), Arc::new(AtomicBool::new(false)), true)
            .await
            .unwrap_err();
        assert!(error.text.contains("изображения"), "{error}");
        assert!(accepts_images(ProviderId::Chatgpt, None) && accepts_images(ProviderId::Claude, None));
        assert!(!accepts_images(ProviderId::Antigravity, None));
        // Behind a key there are models of both kinds. One that is not known to take none is tried.
        for (pictures, sees) in [(Some(true), true), (None, true), (Some(false), false)] {
            assert_eq!(accepts_images(ProviderId::Api(1), pictures), sees);
        }
    }

    #[test]
    fn a_provider_is_written_as_the_window_knows_it() {
        let named = [(ProviderId::Chatgpt, "chatgpt"), (ProviderId::Antigravity, "antigravity"), (ProviderId::Claude, "claude")];
        for (provider, code) in named.into_iter().chain([(ProviderId::Api(3), "api-3"), (ProviderId::Api(u32::MAX), "api-4294967295")]) {
            assert_eq!((provider.code().as_str(), ProviderId::parse(code)), (code, Some(provider)));
            assert_eq!(serde_json::to_value(provider).unwrap(), json!(code));
            assert_eq!(serde_json::from_value::<ProviderId>(json!(code)).unwrap(), provider);
        }
        // One service has one name.
        for stranger in ["", "api", "api-", "api-0", "api-03", "api-+3", "API-3", "api-3 ", "api--3", "api-99999999999", "own-model"] {
            assert!(ProviderId::parse(stranger).is_none() && serde_json::from_value::<ProviderId>(json!(stranger)).is_err(), "{stranger}");
        }
    }

    #[tokio::test]
    async fn a_connection_by_a_key_answers_translates_and_compresses() {
        use api::fake_api::{FakeApi, Reply};
        let fake = FakeApi::start(|asked| match asked.method.as_str() {
            "GET" => Reply::json(200, json!({"data":[{"id":"m","context_length":64000},{"id":"small"}]})),
            _ if asked.headers.get("authorization").is_some_and(|key| key.contains("key-2")) => Reply::json(401, json!({"error":{"message":"Invalid key"}})),
            _ => Reply::json(200, json!({"choices":[{"message":{"content":"Готово"},"finish_reason":"stop"}],"usage":{"prompt_tokens":7,"completion_tokens":1}})),
        })
        .await;
        let providers = Providers::new(PathBuf::new(), "no-such-agy".into(), PathBuf::new(), "no-such-claude".into()).unwrap();
        let ours = ProviderId::Api(3);
        let no = || Arc::new(AtomicBool::new(false));
        let gone = |failure: Failure| assert_eq!((failure.kind, failure.text.as_str()), (FailureKind::Refused, GONE));
        gone(providers.catalog_snapshot(ours).unwrap_err());
        gone(providers.answer(ours, "Вопрос", &[], no_delta(), no(), true).await.unwrap_err());
        let connection = api::Connection { id: 3, service: "custom".into(), name: "Своя".into(), address: fake.address.clone(), model: Some("m".into()), ..Default::default() };
        providers.put_api(connection, Ok("key-1".into()));
        let catalog = providers.refresh_models(ours, false, no()).await.unwrap();
        assert_eq!((catalog.selected.as_deref(), catalog.models[0].context_window, catalog.connected), (Some("m"), Some(64_000), true));
        // The same words before the materials as the subscriptions have, and those of the translation for a translation.
        let answer = providers.answer(ours, "Вопрос", &["AAAA".into()], no_delta(), no(), true).await.unwrap();
        assert_eq!((answer.text.as_str(), input_tokens(&answer.usage)), ("Готово", 7));
        assert_eq!(providers.compress(ours, "Сожми", no()).await.unwrap(), "Готово");
        assert_eq!(providers.translate(ours, Some("small"), "Переводи.", "Hello", no()).await.unwrap(), "Готово");
        let asked = fake.questions();
        let sent = |index: usize| asked[index].body.clone();
        assert_eq!((&sent(0)["messages"][0]["content"], &sent(0)["messages"][1]["content"][0]["text"]), (&json!(chatgpt::ANSWER_INSTRUCTIONS), &json!("Вопрос")));
        assert_eq!((&sent(1)["messages"][0]["content"], &sent(1)["messages"][1]["content"]), (&json!(chatgpt::ANSWER_INSTRUCTIONS), &json!("Сожми")));
        assert_eq!((&sent(2)["model"], &sent(2)["messages"][0]["content"]), (&json!("small"), &json!("Переводи.")));
        // What is too long for the model is refused before it is sent. Nobody knows the memory of the small one.
        assert!(providers.answer(ours, &"а".repeat(200_000), &[], no_delta(), no(), true).await.unwrap_err().is_too_long());
        assert!(providers.translate(ours, Some("small"), "Переводи.", &"а".repeat(30_000), no()).await.unwrap_err().is_too_long());
        providers.select_model(ours, "small").await.unwrap();
        assert_eq!(providers.settled_catalog(ours).await.unwrap().selected.as_deref(), Some("small"));
        providers.reset_context(ours).await.unwrap();
        assert_eq!(fake.questions().len(), 3);
        // Another key takes the place of the first. Once it is refused, only the person has it tried again.
        providers.put_api(providers.api(3).unwrap().connection(), Ok("key-2".into()));
        assert_eq!(providers.answer(ours, "Вопрос", &[], no_delta(), no(), true).await.unwrap_err().kind, FailureKind::SignedOut);
        for (by_hand, questions) in [(false, 4), (true, 5)] {
            assert_eq!(providers.refresh_models(ours, by_hand, no()).await.unwrap_err().kind, FailureKind::SignedOut);
            assert_eq!(fake.questions().len(), questions, "{by_hand}");
        }
        providers.drop_api(3);
        gone(providers.settled_catalog(ours).await.unwrap_err());
    }

    #[tokio::test]
    async fn busy_provider_rejects_model_changes_without_waiting() {
        let providers = Providers::new(PathBuf::new(), PathBuf::new(), PathBuf::new(), PathBuf::new()).unwrap();
        let _held = providers.antigravity.lock().await;
        let answer = tokio::time::timeout(
            Duration::from_millis(200),
            providers.select_model(ProviderId::Antigravity, "chosen"),
        )
        .await;
        assert!(answer.unwrap().unwrap_err().text.contains("Дождись"));
        assert!(providers.confirm_budget(100).await.is_err());
    }

    #[tokio::test]
    async fn a_request_waits_for_a_busy_client_until_it_is_cancelled() {
        let providers = Providers::new(PathBuf::from("missing-test-registration"), PathBuf::from("missing-test-cli"),
            PathBuf::from("unused"), PathBuf::from("missing-test-claude")).unwrap();
        let held = providers.claude.lock().await;
        let cancel = Arc::new(AtomicBool::new(false));
        let waiting = providers.translate(ProviderId::Claude, None, "Переводи.", "Hello", cancel.clone());
        tokio::pin!(waiting);
        assert!(tokio::time::timeout(Duration::from_millis(100), &mut waiting).await.is_err(), "ждёт клиента, а не отказывает сразу");
        cancel.store(true, Ordering::Release);
        let stopped = tokio::time::timeout(Duration::from_secs(1), waiting).await.expect("отмена прекращает ожидание");
        assert_eq!(stopped.unwrap_err(), Failure::cancelled());
        drop(held);
    }

    #[tokio::test]
    async fn a_check_waits_for_a_client_taken_for_a_moment() {
        let folder = std::env::temp_dir().join(format!("check-waits-{:032x}", rand::random::<u128>()));
        let providers = Providers::new(folder.clone(), "no-such-agy".into(), folder.join("work"), "no-such-claude".into()).unwrap();
        let taken = providers.claude.lock().await;
        let check = providers.refresh_models(ProviderId::Claude, false, Arc::new(AtomicBool::new(false)));
        tokio::pin!(check);
        assert!(tokio::time::timeout(Duration::from_millis(100), &mut check).await.is_err(), "ждёт, а не отвечает «занято»");
        drop(taken);
        assert_eq!(check.await.unwrap_err().kind, FailureKind::Missing);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn account_catalog_keeps_all_visible_models_in_order() {
        let models = chatgpt_models(&json!({"models": [
            {"slug":"gpt-astra","display_name":"Astra","visibility":"list"},
            {"slug":"gpt-terra","display_name":"Terra","visibility":"list"},
            {"slug":"gpt-astra","display_name":"Duplicate","visibility":"list"},
            {"slug":"hidden","visibility":"hide"}
        ]}))
        .unwrap();
        assert_eq!(
            models,
            vec![
                ModelOption {
                    id: "gpt-astra".into(),
                    name: "Astra".into(),
                    context_window: None,
                    pictures: None,
                },
                ModelOption {
                    id: "gpt-terra".into(),
                    name: "Terra".into(),
                    context_window: None,
                    pictures: None,
                }
            ]
        );
        assert!(
            chatgpt_models(&json!({"models":[{"slug":"bad\nmodel","visibility":"list"}]})).is_err()
        );
    }

    #[test]
    fn cli_catalog_validates_and_deduplicates_tsv() {
        let models =
            antigravity_models("gemini-a\tGemini A\r\nclaude-b\tClaude B\nclaude-b\tDuplicate\n")
                .unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[1].id, "claude-b");
        assert!(antigravity_models("not a catalog").is_err());
        assert!(antigravity_models("id\tname\textra").is_err());
        assert!(antigravity_models("").unwrap().is_empty());
    }

    #[test]
    fn a_saved_model_is_never_replaced_silently() {
        let mut catalog = Catalog::default();
        let mut selected = |ids: &[&str], saved: Option<&str>, usual: &str| {
            update_catalog(&mut catalog, ids.iter().map(|id| model(id)).collect(), saved, usual);
            catalog.selected.clone()
        };
        assert_eq!(selected(&["a", "b"], Some("b"), "a").as_deref(), Some("b"));
        assert_eq!(selected(&["a"], Some("b"), "a"), None, "пропала из каталога — не выбрана никакая");
        assert_eq!(selected(&["a", "b"], Some("b"), "a").as_deref(), Some("b"), "вернулась — выбрана снова");
        let mut fresh = Catalog::default();
        update_catalog(&mut fresh, vec![model("x"), model("a")], None, "a");
        assert_eq!(fresh.selected.as_deref(), Some("a"));
        update_catalog(&mut fresh, vec![model("x"), model("y")], None, "a");
        assert_eq!(fresh.selected.as_deref(), Some("x"), "модель никто не выбирал: обычная, а без неё первая");
        assert!(select_catalog(&mut fresh, "missing").is_err());
    }

    #[tokio::test]
    async fn the_chosen_model_outlives_a_new_path_to_the_program() {
        let folder = std::env::temp_dir().join(format!("chosen-model-{:032x}", rand::random::<u128>()));
        let providers = Providers::new(folder.clone(), "no-such-agy".into(), folder.join("work"), "no-such-claude".into()).unwrap();
        providers.remember_model(ProviderId::Claude, Some("opus".into()));
        providers.remember_model(ProviderId::Antigravity, Some("gemini".into()));
        providers.remember_model(ProviderId::Chatgpt, Some("gpt".into()));
        assert_eq!(providers.chatgpt.lock().await.saved.as_deref(), Some("gpt"));
        providers.claude.lock().await.catalog.models = vec![model("opus"), model("sonnet")];
        providers.select_model(ProviderId::Claude, "sonnet").await.unwrap();
        let told = Arc::new(AtomicBool::new(false));
        providers.watch({
            let told = told.clone();
            Arc::new(move |_| told.store(true, Ordering::Release))
        });
        for service in [ProviderId::Claude, ProviderId::Antigravity] {
            providers.configure_cli(service, "another-program".into()).await.unwrap();
        }
        assert_eq!(providers.claude.lock().await.saved.as_deref(), Some("sonnet"));
        assert_eq!(providers.antigravity.lock().await.saved.as_deref(), Some("gemini"));
        providers.claude.lock().await.events.send(ProviderEvent::Retrying { provider: ProviderId::Claude, reason: String::new() });
        assert!(told.load(Ordering::Acquire), "и новая программа сообщает о повторах");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn callback_binds_state_and_registered_client() {
        let good = "/auth/callback?state=expected&code=test&client_id=oaiapp_test";
        // A new registration takes the id that comes with the code, a known one only its own.
        for client in [Some("oaiapp_test"), None] {
            assert_eq!(validate_callback(good, "expected", client).unwrap(), ("test".into(), "oaiapp_test".into()));
        }
        let without_id = "/auth/callback?state=expected&code=test";
        assert_eq!(validate_callback(without_id, "expected", Some("oaiapp_test")).unwrap().1, "oaiapp_test");
        for target in [without_id, "/auth/callback?state=expected&code=test&client_id=dynamic_agent_client", "/auth/callback?state=expected&code=test&client_id=a%20b"] {
            assert_eq!(validate_callback(target, "expected", None).unwrap_err().kind, FailureKind::Unavailable, "{target}");
        }
        for target in [
            "/auth/callback?state=wrong&code=test",
            "/auth/callback?state=expected&state=expected&code=test",
            "/auth/callback?state=expected&code=test&client_id=other",
            "/auth/callback?state=expected&error=access_denied",
            "/other?state=expected&code=test",
        ] {
            assert!(validate_callback(target, "expected", Some("oaiapp_test")).is_err());
        }
    }

    #[test]
    fn sse_reassembles_fragmented_unicode_and_requires_completion() {
        let source = concat!("data: {\"type\":\"response.output_text.delta\",\"delta\":\"Привет\"}\r\n\r\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"total_tokens\":3}}}\r\n\r\n");
        let mut parser = ResponseAccumulator::default();
        let mut output = String::new();
        for byte in source.as_bytes() {
            for delta in parser.push(&[*byte]).unwrap() {
                output.push_str(&delta);
            }
        }
        assert_eq!(output, "Привет");
        let (text, usage) = parser.finish().unwrap();
        assert_eq!(text, "Привет");
        assert_eq!(usage["total_tokens"], 3);
        let mut incomplete = ResponseAccumulator::default();
        incomplete
            .push(b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}\n\n")
            .unwrap();
        assert!(incomplete.finish().is_err());
    }

    #[test]
    fn a_failed_stream_has_its_kind() {
        use FailureKind::*;
        let failed = |code: &str| json!({"type": "response.failed", "response": {"error": {"code": code, "message": "person@example.invalid"}}});
        for (event, kind, code) in [
            (failed("subscription_sharing_usage_limit_exceeded"), Refused, Some("subscription_sharing_usage_limit_exceeded")),
            (failed("subscription_sharing_usage_unavailable"), Unavailable, Some("subscription_sharing_usage_unavailable")),
            (failed("server_error"), Unavailable, Some("server_error")),
            // The model stopped at a limit of its own: the service works.
            (json!({"type": "response.incomplete", "response": {"incomplete_details": {"reason": "max_output_tokens"}}}), Refused, Some("max_output_tokens")),
            (json!({"type": "error", "code": "subscription_sharing_usage_limit_exceeded"}), Refused, Some("subscription_sharing_usage_limit_exceeded")),
            (json!({"type": "error", "error": {"code": "rate_limit"}}), Unavailable, Some("rate_limit")),
            (json!({"type": "error"}), Unavailable, None),
        ] {
            let mut parser = ResponseAccumulator::default();
            parser.push(b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}\n\n").unwrap();
            let failure = parser.push(format!("data: {event}\n\n").as_bytes()).unwrap_err();
            assert_eq!((failure.kind, failure.code.as_deref()), (kind, code), "{event}");
            assert!(!failure.text.contains("person@"), "{failure}");
        }
    }

    #[test]
    fn completed_sse_preserves_code_indentation_and_trailing_newlines() {
        let original = "    code();\n\n";
        let mut parser = ResponseAccumulator::default();
        let chunk = format!(
            "data: {}\n\ndata: {}\n\n",
            json!({"type":"response.output_text.delta","delta":original}),
            json!({"type":"response.completed","response":{"status":"completed"}})
        );
        assert_eq!(
            parser.push(chunk.as_bytes()).unwrap(),
            vec![original.to_string()]
        );
        assert_eq!(parser.finish().unwrap().0, original);
    }
}
