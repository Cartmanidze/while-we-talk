//! The login of ChatGPT: what of it lies on the disk, when OpenAI renews it, how it ends and what the refusals of OpenAI mean.
//! A key that renews the login works once, so the client, its copies and the checks share one `LoginStore`.

use super::*;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};

/// An access has to outlive a request to a model with its answer.
pub(super) const REQUEST_MARGIN: Duration = Duration::from_secs(95);
/// A check renews the login earlier, so that an answer does not wait for it.
pub(super) const CHECK_MARGIN: Duration = Duration::from_secs(300);
/// How long OpenAI may answer anything but a request to a model.
pub(super) const SERVICE_TIME: Duration = Duration::from_secs(30);
/// What the app asks for at the sign-in.
pub(super) const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
/// Of these rights, the one to use the subscription.
const SUBSCRIPTION: &str = "chatgpt.tokens.use.direct";
/// The only codes that end the login.
const ENDED: [&str; 7] = [
    "invalid_grant", "invalid_refresh_token", "token_expired", "refresh_token_expired", "refresh_token_invalidated", "refresh_token_reused", "invalid_client",
];

pub(super) const ISSUER: &str = "https://auth.openai.com";

/// With this id a new registration is asked for. OpenAI gives the real one together with the code of the sign-in.
pub(super) const NEW_CLIENT: &str = "dynamic_agent_client";
/// The name that the person sees in the settings of ChatGPT.
pub(super) const APP_NAME: &str = "While We Talk";
/// The registrations of the versions before 0.11 were made by hand, under this name.
const OLD_APP_NAME: &str = "Local Speech Subscription Check";

/// registration.json: what OpenAI knows the app on this computer as. It outlives the login.
/// `client_id` stays at its old place: earlier versions of the app read it.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Registration {
    pub client_id: String,
    #[serde(default)]
    pub app_name: Option<String>,
    /// Whose it is: SHA-256 of the account. OpenAI binds a registration to the account that signed in first.
    #[serde(default)]
    pub account: Option<String>,
}
impl Registration {
    pub fn name(&self) -> &str {
        self.app_name.as_deref().unwrap_or(OLD_APP_NAME)
    }
}
pub(super) fn fingerprint(subject: &str) -> String {
    format!("{:x}", Sha256::digest(subject.as_bytes()))
}

/// Where OpenAI is. The tests have a server of their own.
#[derive(Clone)]
pub(super) struct Endpoints {
    pub issuer: String,
    pub resource: String,
}
impl Default for Endpoints {
    fn default() -> Self {
        Self { issuer: ISSUER.into(), resource: "https://api.openai.com/v1".into() }
    }
}

/// Seconds since 1970. The login outlives the sleep of the computer and a restart, so its times go by the usual clock.
pub(super) type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// The login as it lies on the disk. After it has ended only the tokens are gone: the rest says who to expect next time.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Record {
    pub client_id: String,
    pub host_id: String,
    pub subject: String,
    pub email: Option<String>,
    pub id_token: Option<String>,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub scope: String,
    pub issued_at: i64,
    pub expires_at: i64,
    pub earliest_refresh_at: Option<i64>,
    pub budget_confirmed: bool,
}
/// Only which fields are filled: the values are secrets.
impl std::fmt::Debug for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Record")
            .field("email", &self.email.is_some())
            .field("id_token", &self.id_token.is_some())
            .field("access_token", &self.access_token.is_some())
            .field("refresh_token", &self.refresh_token.is_some())
            .field("budget_confirmed", &self.budget_confirmed)
            .finish_non_exhaustive()
    }
}
impl Record {
    /// Takes what a token answer of OpenAI gives. False: it has no access that the app understands. A new key is taken even then.
    pub fn take(&mut self, answer: &Value, asked_at: i64) -> bool {
        let text = |name: &str| answer.get(name).and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_owned);
        if let Some(key) = text("refresh_token") {
            self.refresh_token = Some(key);
        }
        let bearer = text("token_type").is_none_or(|kind| kind.eq_ignore_ascii_case("bearer"));
        let seconds = answer.get("expires_in").and_then(Value::as_i64).filter(|seconds| *seconds > 0);
        let (Some(access), Some(seconds), true) = (text("access_token"), seconds, bearer) else { return false };
        self.access_token = Some(access);
        self.issued_at = asked_at;
        self.expires_at = asked_at.saturating_add(seconds);
        // OpenAI tells this time by its own clock. One that is not before the end of the access is not believed: the clock of
        // the computer is behind, or the number is in milliseconds.
        self.earliest_refresh_at = answer.get("earliest_refresh_at").and_then(moment).filter(|at| *at < self.expires_at);
        // Unsaid means as before.
        if let Some(scope) = answer.get("scope").and_then(Value::as_str) {
            self.scope = scope.into();
        }
        true
    }
    /// The login has not ended.
    pub fn signed_in(&self) -> bool {
        self.access_token.is_some()
    }
    /// Whether OpenAI lets this login use the subscription.
    pub fn fits(&self) -> Result<(), Failure> {
        let allowed = self.scope.split_whitespace().any(|right| right == SUBSCRIPTION);
        allowed.then_some(()).ok_or_else(|| Failure::unsuitable(NO_RIGHT))
    }
    /// The clock was set back since the access was given, so its times mean nothing.
    fn from_the_future(&self, now: i64) -> bool {
        now < self.issued_at
    }
    /// `margin`, but not more than half of the life of the access: a short one would be renewed in a circle.
    fn margin(&self, margin: Duration) -> i64 {
        (margin.as_secs() as i64).min((self.expires_at - self.issued_at) / 2)
    }
    fn outlives(&self, now: i64, margin: Duration) -> bool {
        let left = self.expires_at - now;
        !self.from_the_future(now) && left > 0 && left >= self.margin(margin)
    }
    /// The time that OpenAI named for the next renewal has not come yet.
    fn too_early(&self, now: i64) -> bool {
        !self.from_the_future(now) && self.earliest_refresh_at.is_some_and(|at| now < at)
    }
}
/// Seconds since 1970 or a date with a time.
fn moment(value: &Value) -> Option<i64> {
    let number = value.as_i64().or_else(|| value.as_f64().map(|seconds| seconds as i64));
    number.or_else(|| chrono::DateTime::parse_from_rfc3339(value.as_str()?).ok().map(|time| time.timestamp()))
}

/// The one login of the app.
#[derive(Clone)]
pub(super) struct LoginStore(Arc<Shared>);
struct Shared {
    folder: PathBuf,
    http: reqwest::Client,
    endpoints: Endpoints,
    clock: Clock,
    events: Events,
    login: std::sync::Mutex<Login>,
    /// Held while OpenAI changes the key: one change at a time.
    turn: Mutex<()>,
    closing: AtomicBool,
}
#[derive(Default)]
struct Login {
    record: Option<Record>,
    /// The disk did not take the record.
    unsaved: bool,
    /// How many renewals have ended, and how the last one failed.
    renewals: u64,
    failure: Option<Failure>,
    registration: Option<Registration>,
    /// The person signed out, and OpenAI did not say that it cancelled the key.
    unconfirmed: bool,
}

impl LoginStore {
    pub fn new(folder: PathBuf, http: reqwest::Client, endpoints: Endpoints, clock: Clock, events: Events) -> Self {
        Self(Arc::new(Shared { folder, http, endpoints, clock, events, login: Default::default(), turn: Mutex::new(()), closing: AtomicBool::new(false) }))
    }
    /// Reads the login of the last run. Only after the room store is open: a second copy of the app must not spend the same key.
    /// A file that cannot be read stays where it is until the next sign-in.
    pub fn load(&self) {
        let file = secret_file::read(&self.file()).ok().flatten();
        let registration = std::fs::read(self.registration_file()).ok();
        let registration = registration.and_then(|bytes| serde_json::from_slice::<Registration>(&bytes).ok());
        let mut login = self.login();
        login.record = file.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        login.registration = registration.filter(|known| valid_id(&known.client_id) && known.client_id != NEW_CLIENT);
    }
    /// What the window shows: `listed`, the models of the last check, and what the login says. Without a login there are no models.
    pub fn catalog(&self, listed: &Catalog) -> Catalog {
        let login = self.login();
        let record = login.record.as_ref().filter(|record| record.signed_in());
        let note = match record {
            Some(_) => login.unsaved.then_some("Вход не сохранился: после перезапуска понадобится войти снова"),
            None => login.unconfirmed.then_some("Вход стёрт на компьютере. OpenAI отмену не подтвердила. Отключить приложение можно в настройках ChatGPT"),
        };
        Catalog {
            connected: record.is_some(),
            budget_confirmed: record.is_some_and(|record| record.budget_confirmed),
            note: note.map(str::to_owned),
            registered: login.registration.is_some(),
            app_name: login.registration.as_ref().map(|known| known.name().to_owned()),
            account: record.and_then(|record| record.email.clone()).map(Account),
            ..record.map(|_| listed.clone()).unwrap_or_default()
        }
    }
    pub fn registration(&self) -> Option<Registration> {
        self.login().registration.clone()
    }
    /// The number of this installation. It is made once, before the first sign-in, and stays with every account.
    pub fn host_id(&self) -> Result<String, Failure> {
        let file = self.0.folder.join("host-id.json");
        let known = match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes).unwrap_or_default(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Value::Null,
            Err(_) => return Err(Failure::unavailable("Не удалось прочитать файл в папке приложения")),
        };
        if let Some(id) = known["ext_agent_host_id"].as_str().filter(|id| id.starts_with("urn:uuid:") && id.len() == 45) {
            return Ok(id.to_owned());
        }
        let id = new_host_id();
        let saved = std::fs::create_dir_all(&self.0.folder).and_then(|()| replace_file(&file, json!({"ext_agent_host_id": &id}).to_string().as_bytes()));
        saved.or_unavailable("Не удалось записать файл в папку приложения. Проверь место на диске")?;
        Ok(id)
    }
    pub fn endpoints(&self) -> &Endpoints {
        &self.0.endpoints
    }
    pub fn now(&self) -> i64 {
        (self.0.clock)()
    }
    pub fn record(&self) -> Option<Record> {
        self.login().record.clone()
    }
    /// An access that lives longer than `margin`. Renews it when needed; a dropped wait does not stop the renewal.
    pub async fn access(&self, margin: Duration) -> Result<String, Failure> {
        self.save_again();
        let (record, access) = self.usable()?;
        let now = self.now();
        if record.outlives(now, margin) {
            return Ok(access);
        }
        let lives = record.expires_at > now || record.from_the_future(now);
        if record.refresh_token.is_none() {
            return if lives { Ok(access) } else { Err(self.end(&record, ended())) };
        }
        if lives && record.too_early(now) {
            return Ok(access);
        }
        match self.renew(access.clone()).await {
            // The check wanted to renew it early. There is still time for that.
            Err(failure) if failure.kind == FailureKind::Unavailable && record.outlives(now, REQUEST_MARGIN) => Ok(access),
            result => result,
        }
    }
    /// OpenAI answered 401 to `used`: another access, renewed at most once for all who hold the same one. The time named for
    /// the next renewal is no obstacle: OpenAI takes one before it too, and its answer tells whether the login is over.
    pub async fn after_unauthorized(&self, used: &str) -> Result<String, Failure> {
        let (record, access) = self.usable()?;
        if access != used {
            return self.access(REQUEST_MARGIN).await;
        }
        if record.refresh_token.is_none() {
            return Err(self.end(&record, ended()));
        }
        self.renew(access).await
    }
    pub fn replace(&self, record: Record) {
        self.keep(&mut self.login(), record);
    }
    /// A sign-in is verified: its login takes the place of the old one. The key of another registration is of no use
    /// any more, so it is cancelled, beside the work of the new login.
    pub async fn sign_in(&self, record: Record, registration: Registration) {
        // A renewal on its way brings a newer key: that one is to be cancelled.
        let _turn = self.0.turn.lock().await;
        let old = self.record().filter(|old| old.client_id != record.client_id);
        self.replace(record);
        // If the disk does not take it, the next sign-in after a restart registers the app anew.
        let _ = serde_json::to_vec(&registration).map(|bytes| replace_file(&self.registration_file(), &bytes));
        let mut login = self.login();
        login.registration = Some(registration);
        login.unconfirmed = false;
        if let Some(old) = old {
            let store = self.clone();
            tokio::spawn(async move { store.cancel(&old).await });
        }
    }
    /// Cancels the key at OpenAI and wipes the login. The registration stays: the next sign-in is for the same account.
    /// False: OpenAI did not confirm, and the login is gone all the same.
    pub async fn sign_out(&self) -> Result<bool, Failure> {
        let _turn = self.0.turn.lock().await;
        let confirmed = match self.record() {
            Some(record) => self.cancel(&record).await,
            None => true,
        };
        match std::fs::remove_file(self.file()) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(Failure::unavailable("Не удалось стереть вход с диска. Попробуй ещё раз")),
            _ => {}
        }
        let mut login = self.login();
        (login.record, login.unsaved, login.unconfirmed) = (None, false, !confirmed);
        Ok(confirmed)
    }
    /// Asks OpenAI to cancel the key of a login: up to three times, 30 seconds in all.
    async fn cancel(&self, record: &Record) -> bool {
        let Some(key) = record.refresh_token.as_deref() else { return true };
        let form = [("token", key), ("token_type_hint", "refresh_token"), ("client_id", record.client_id.as_str())];
        let tries = async {
            for pause in [0, 1, 3] {
                tokio::time::sleep(Duration::from_secs(pause)).await;
                match exchange(self.0.http.post(format!("{}/api/accounts/oauth/revoke", self.0.endpoints.issuer)).form(&form)).await {
                    Ok((200..=299, _)) => return true,
                    Ok((500.., _)) | Err(_) => {}
                    // OpenAI understood and refused: another try would end the same.
                    Ok(_) => return false,
                }
            }
            false
        };
        tokio::time::timeout(SERVICE_TIME, tries).await.unwrap_or(false)
    }
    pub fn confirm_budget(&self) -> Result<(), Failure> {
        let mut login = self.login();
        let record = login.record.clone().filter(Record::signed_in);
        let record = record.ok_or_else(|| Failure::refused("Сначала войди в ChatGPT"))?;
        self.keep(&mut login, Record { budget_confirmed: true, ..record });
        Ok(())
    }
    /// How long until a renewal in the background: 5 minutes before the end, never before OpenAI allows it.
    /// `None`: there is nothing to renew.
    pub fn renewal_in(&self) -> Option<Duration> {
        let record = self.record().filter(|record| record.refresh_token.is_some())?;
        let now = self.now();
        if record.from_the_future(now) {
            return Some(Duration::ZERO);
        }
        let at = (record.expires_at - record.margin(CHECK_MARGIN)).max(record.earliest_refresh_at.unwrap_or(i64::MIN));
        Some(Duration::from_secs(at.saturating_sub(now).max(0) as u64))
    }
    /// The app closes: waits for a renewal on its way, up to 30 seconds, and starts no other.
    pub async fn settle(&self) {
        self.0.closing.store(true, Ordering::Release);
        let _ = tokio::time::timeout(SERVICE_TIME, self.0.turn.lock()).await;
        self.save_again();
    }

    /// Goes in a task of its own: a request that is stopped meanwhile does not break it off.
    async fn renew(&self, stale: String) -> Result<String, Failure> {
        let seen = self.login().renewals;
        let store = self.clone();
        let renewal = tokio::spawn(async move { store.renew_in_turn(&stale, seen).await });
        renewal.await.or_unavailable("OpenAI не продлила вход")?
    }
    /// `stale`: the access to replace. `seen`: how many renewals had ended when the request for this one came.
    async fn renew_in_turn(&self, stale: &str, seen: u64) -> Result<String, Failure> {
        let _turn = self.0.turn.lock().await;
        // Another renewal has ended while this one waited: its result is the result for all.
        let (renewals, failure) = {
            let login = self.login();
            (login.renewals, login.failure.clone())
        };
        if let Some(failure) = failure.filter(|_| renewals != seen) {
            return Err(failure);
        }
        let (record, access) = self.usable()?;
        if access != stale {
            return Ok(access);
        }
        if self.0.closing.load(Ordering::Acquire) {
            return Err(Failure::cancelled());
        }
        let started = Instant::now();
        let result = self.ask(&record).await.and_then(|()| self.usable());
        let failure = result.as_ref().err().cloned();
        {
            let mut login = self.login();
            login.renewals += 1;
            login.failure = failure.clone();
        }
        self.0.events.send(ProviderEvent::Renewed { took: started.elapsed(), failure });
        result.map(|(_, access)| access)
    }
    /// Asks OpenAI for the next access and key. They are on the disk before anybody uses them.
    async fn ask(&self, record: &Record) -> Result<(), Failure> {
        let asked_at = self.now();
        let form = [
            ("grant_type", "refresh_token"),
            ("client_id", record.client_id.as_str()),
            ("refresh_token", record.refresh_token.as_deref().unwrap_or_default()),
            ("resource", self.0.endpoints.resource.as_str()),
        ];
        let request = self.0.http.post(format!("{}/api/accounts/oauth/token", self.0.endpoints.issuer)).form(&form);
        let (status, answer) = exchange(request).await?;
        if !(200..300).contains(&status) {
            let failure = refusal(Purpose::Renewal, status, &answer);
            return Err(if failure.kind == FailureKind::SignedOut { self.end(record, failure) } else { failure });
        }
        // A login that came meanwhile has an access of its own.
        let mut understood = true;
        self.change(record, |login| understood = login.take(&answer, asked_at));
        understood.then_some(()).or_unavailable("OpenAI ответила непонятно и не продлила вход")
    }
    /// The login is over: its tokens go, and the rest stays for the next sign-in. After `invalid_client` OpenAI does not
    /// know the registration either.
    fn end(&self, record: &Record, failure: Failure) -> Failure {
        self.change(record, |login| (login.access_token, login.refresh_token) = (None, None));
        if failure.code.as_deref() == Some("invalid_client") {
            let _ = std::fs::rename(self.registration_file(), self.0.folder.join("registration.old.json"));
            self.login().registration = None;
        }
        failure
    }
    /// Changes the login that a request went with. One that came meanwhile stays as it is.
    fn change(&self, was: &Record, change: impl FnOnce(&mut Record)) {
        let mut login = self.login();
        let same = |now: &Record| (&now.access_token, &now.refresh_token) == (&was.access_token, &was.refresh_token);
        if let Some(mut record) = login.record.clone().filter(same) {
            change(&mut record);
            self.keep(&mut login, record);
        }
    }
    /// The disk first, then the memory. A record that the disk does not take works from the memory.
    fn keep(&self, login: &mut Login, record: Record) {
        login.unsaved = self.save(&record).is_err();
        login.record = Some(record);
    }
    fn save(&self, record: &Record) -> Result<(), String> {
        let bytes = serde_json::to_vec(record).map_err(|_| "Не удалось подготовить вход к записи")?;
        std::fs::create_dir_all(&self.0.folder).map_err(|_| "Не удалось создать папку входа")?;
        secret_file::write(&self.file(), &bytes)
    }
    fn save_again(&self) {
        let mut login = self.login();
        if let Some(record) = login.record.clone().filter(|_| login.unsaved) {
            self.keep(&mut login, record);
        }
    }
    /// The login and its access, if requests may go with them.
    fn usable(&self) -> Result<(Record, String), Failure> {
        let record = self.record().ok_or_else(signed_out)?;
        let access = record.access_token.clone().ok_or_else(signed_out)?;
        record.fits()?;
        Ok((record, access))
    }
    fn login(&self) -> std::sync::MutexGuard<'_, Login> {
        self.0.login.lock().unwrap()
    }
    fn file(&self) -> PathBuf {
        self.0.folder.join("login.dat")
    }
    fn registration_file(&self) -> PathBuf {
        self.0.folder.join("registration.json")
    }
}
/// A random UUID, version 4.
fn new_host_id() -> String {
    let mut bytes: [u8; 16] = rand::random();
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("urn:uuid:{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

const NO_RIGHT: &str = "OpenAI не разрешает этому входу обращаться к моделям. Войди снова";
pub(super) fn signed_out() -> Failure {
    Failure::signed_out("Нужен вход в ChatGPT")
}
fn ended() -> Failure {
    Failure::signed_out("OpenAI больше не принимает сохранённый вход. Войди снова")
}

/// Sends a request. No answer: `Unavailable`.
pub(super) async fn reach(request: reqwest::RequestBuilder) -> Result<reqwest::Response, Failure> {
    let silent = |error: reqwest::Error| if error.is_timeout() && !error.is_connect() { "Сервер OpenAI не отвечает" } else { "Нет связи с OpenAI" };
    request.send().await.map_err(|error| Failure::unavailable(silent(error)))
}
/// The code and the body of an answer that comes in 30 seconds. The body is `Null` when it is not JSON.
pub(super) async fn exchange(request: reqwest::RequestBuilder) -> Result<(u16, Value), Failure> {
    let response = reach(request.timeout(SERVICE_TIME)).await?;
    let status = response.status().as_u16();
    Ok((status, bounded_json(response, 2_000_000).await.unwrap_or(Value::Null)))
}
pub(super) async fn bounded_json(response: reqwest::Response, limit: usize) -> Result<Value, String> {
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| "Ответ OpenAI прерван")?;
        if bytes.len() + chunk.len() > limit {
            return Err("Ответ OpenAI слишком большой".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "OpenAI вернул неверный формат ответа".into())
}

/// What a request to OpenAI was for: the same code means different things.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Purpose {
    SignIn,
    Renewal,
    Check,
    Model,
}
/// Why OpenAI turned a request down. Its own words go nowhere, only its code does.
pub(super) fn refusal(purpose: Purpose, status: u16, body: &Value) -> Failure {
    let error = body.get("error");
    let code = error.and_then(Value::as_str).or_else(|| error?.get("code")?.as_str()).unwrap_or_default();
    let failure = match (purpose, status) {
        (Purpose::Renewal, 400..=499) if ENDED.contains(&code) => ended(),
        (_, 503) if !code.is_empty() => Failure::unavailable("Подписка ChatGPT сейчас недоступна"),
        (_, 500..=599) => Failure::unavailable("Сервер OpenAI не отвечает"),
        (Purpose::Model, 429) => Failure::refused(CHATGPT_LIMIT),
        (_, 429) => Failure::unavailable("OpenAI просит подождать"),
        (_, 403) if code == "subscription_sharing_user_not_eligible" => {
            Failure::unsuitable("Подписку этого аккаунта ChatGPT нельзя использовать в других приложениях")
        }
        (_, 403) if code == "subscription_sharing_route_not_supported" || code.starts_with("chatpass_v2_") => Failure::unsuitable(NO_RIGHT),
        (_, 403) => Failure::unavailable("OpenAI не принимает запросы из этой сети"),
        (Purpose::SignIn, _) => Failure::unavailable("OpenAI не завершила вход. Попробуй войти ещё раз"),
        (Purpose::Renewal, _) => Failure::unavailable("OpenAI не продлила вход"),
        // The login has been renewed just before.
        (_, 401) => Failure::unsuitable("OpenAI не принимает вход приложения. Проверь его доступ в настройках ChatGPT или войди снова"),
        (Purpose::Model, 400) if code == failure::TOO_LONG => Failure::too_long(),
        (Purpose::Model, 400..=499) => Failure::refused("OpenAI отклонила запрос. Проверь выбранную модель"),
        (Purpose::Check, 400..=499) => Failure::refused("OpenAI отклонила запрос списка моделей"),
        _ => Failure::unavailable("OpenAI ответила непонятно"),
    };
    let named = failure.clone().with_code(code);
    if named.code.is_some() { named } else { failure.with_code(status.to_string()) }
}

#[cfg(test)]
mod tests {
    use super::super::fake_openai::{record, renewed, saved, store, store_at, NOW, TOKEN};
    use super::*;
    use std::path::Path;

    fn signed_in(login: &LoginStore) -> bool {
        login.record().is_some_and(|record| record.signed_in())
    }

    #[tokio::test]
    async fn two_requests_at_once_renew_the_login_once() {
        let (folder, openai, login) = store("together", 60).await;
        openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")), Duration::from_millis(200));
        let (first, second) = tokio::join!(login.access(REQUEST_MARGIN), login.access(REQUEST_MARGIN));
        assert_eq!((first.unwrap().as_str(), second.unwrap().as_str()), ("access-2", "access-2"));
        let asked = openai.asked(TOKEN);
        assert_eq!(asked.len(), 1);
        let form = |name: &str| asked[0].form.get(name).map(String::as_str);
        assert_eq!((form("grant_type"), form("client_id"), form("refresh_token")), (Some("refresh_token"), Some("oaiapp_test"), Some("refresh-1")));
        assert_eq!((form("resource"), form("scope")), (Some(openai.endpoints.resource.as_str()), None));
        assert_eq!(saved(&folder).refresh_token.as_deref(), Some("refresh-2"));
        // A renewal that went wrong is one for all who waited for it, too: nobody waits for a second one.
        let (_, openai, login) = store("together-silent", 60).await;
        openai.answer(TOKEN, 500, "{}".into(), Duration::from_millis(200));
        let (first, second) = tokio::join!(login.access(REQUEST_MARGIN), login.access(REQUEST_MARGIN));
        assert_eq!((first.unwrap_err().kind, second.unwrap_err().kind), (FailureKind::Unavailable, FailureKind::Unavailable));
        assert_eq!(openai.asked(TOKEN).len(), 1);
    }
    #[tokio::test]
    async fn a_stopped_answer_does_not_break_a_renewal_and_closing_waits_for_it() {
        let (folder, openai, login) = store("stopped", 60).await;
        openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")), Duration::from_millis(400));
        assert!(tokio::time::timeout(Duration::from_millis(100), login.access(REQUEST_MARGIN)).await.is_err());
        login.settle().await;
        assert_eq!(saved(&folder).refresh_token.as_deref(), Some("refresh-2"));
        assert_eq!(login.after_unauthorized("access-2").await.unwrap_err().kind, FailureKind::Cancelled);
        assert_eq!(openai.asked(TOKEN).len(), 1, "при закрытии новое продление не начинается");
    }
    #[tokio::test]
    async fn only_the_listed_codes_end_the_login() {
        for code in ["invalid_grant", "invalid_refresh_token", "token_expired", "refresh_token_expired", "refresh_token_invalidated", "refresh_token_reused", "invalid_client"] {
            for body in [json!({"error": code}), json!({"error": {"code": code}})] {
                let (folder, openai, login) = store("ended", 60).await;
                std::fs::write(folder.join("registration.json"), "{}").unwrap();
                openai.answer(TOKEN, 400, body.to_string(), Duration::ZERO);
                let failure = login.access(REQUEST_MARGIN).await.unwrap_err();
                assert_eq!((failure.kind, failure.code.as_deref()), (FailureKind::SignedOut, Some(code)));
                let left = saved(&folder);
                assert_eq!((left.access_token, left.refresh_token), (None, None));
                assert!(left.id_token.is_some() && left.email.is_some() && !signed_in(&login));
                assert_eq!(login.renewal_in(), None);
                // Only a registration that OpenAI does not know goes away.
                let registered = |name: &str| folder.join(name).exists();
                assert_eq!((registered("registration.json"), registered("registration.old.json")), (code != "invalid_client", code == "invalid_client"));
                // Without a login nothing is asked again.
                assert_eq!(login.access(REQUEST_MARGIN).await.unwrap_err().kind, FailureKind::SignedOut);
                assert_eq!(openai.asked(TOKEN).len(), 1);
            }
        }
        for (status, body) in [(400, json!({"error": "invalid_request"})), (429, json!({})), (500, json!({})), (500, json!({"error": "invalid_grant"})), (200, json!({"unexpected": true}))] {
            let (folder, openai, login) = store("silent", 60).await;
            openai.answer(TOKEN, status, body.to_string(), Duration::ZERO);
            assert_eq!(login.access(REQUEST_MARGIN).await.unwrap_err().kind, FailureKind::Unavailable, "{status}");
            assert_eq!(saved(&folder).refresh_token.as_deref(), Some("refresh-1"));
        }
        let (_, openai, login) = store("dropped", 60).await;
        openai.drop_next(TOKEN);
        assert_eq!(login.access(REQUEST_MARGIN).await.unwrap_err().kind, FailureKind::Unavailable);
        assert!(signed_in(&login));
    }
    #[tokio::test]
    async fn the_key_of_a_renewal_is_never_lost() {
        let (folder, openai, login) = store("no-new-key", 60).await;
        openai.answer(TOKEN, 200, renewed("access-2", None), Duration::ZERO);
        login.access(REQUEST_MARGIN).await.unwrap();
        assert_eq!(saved(&folder).refresh_token.as_deref(), Some("refresh-1"));
        openai.answer(TOKEN, 200, json!({"refresh_token": "refresh-3"}).to_string(), Duration::ZERO);
        assert_eq!(login.after_unauthorized("access-2").await.unwrap_err().kind, FailureKind::Unavailable);
        assert_eq!(saved(&folder).refresh_token.as_deref(), Some("refresh-3"));
    }
    #[tokio::test]
    async fn a_login_without_the_right_to_the_subscription_stays_but_does_not_fit() {
        let (folder, openai, login) = store("scope", 60).await;
        openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")).replace("chatgpt.tokens.use.direct", "other.right"), Duration::ZERO);
        for _ in 0..2 {
            assert_eq!(login.access(REQUEST_MARGIN).await.unwrap_err().kind, FailureKind::Unsuitable);
        }
        assert_eq!(saved(&folder).refresh_token.as_deref(), Some("refresh-2"));
        // An answer that says nothing of the rights leaves them as they were.
        let (_, openai, login) = store("scope-unsaid", 60).await;
        let mut unsaid: Value = serde_json::from_str(&renewed("access-2", None)).unwrap();
        unsaid.as_object_mut().unwrap().remove("scope");
        openai.answer(TOKEN, 200, unsaid.to_string(), Duration::ZERO);
        assert_eq!(login.access(REQUEST_MARGIN).await.unwrap(), "access-2");
    }
    #[tokio::test]
    async fn a_clock_set_back_does_not_lock_the_login() {
        let (_, openai, login) = store_at("clock", 3000, NOW - 86_400, Some(NOW + 1800)).await;
        assert_eq!(login.renewal_in(), Some(Duration::ZERO));
        openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")), Duration::ZERO);
        assert_eq!(login.access(REQUEST_MARGIN).await.unwrap(), "access-2");
        assert_eq!(login.access(REQUEST_MARGIN).await.unwrap(), "access-2");
        assert_eq!(openai.asked(TOKEN).len(), 1, "новый срок отсчитан по новым часам");
    }
    #[tokio::test]
    async fn a_renewal_does_not_come_before_its_time_or_in_a_circle() {
        let (_, openai, login) = store_at("early", 60, NOW, Some(NOW + 40)).await;
        assert_eq!(login.access(REQUEST_MARGIN).await.unwrap(), "access-1", "ещё живёт");
        assert!(openai.asked(TOKEN).is_empty());
        let (_, openai, login) = store("short", 10).await;
        openai.answer(TOKEN, 200, renewed("access-2", None).replace("3600", "60"), Duration::ZERO);
        for _ in 0..3 {
            assert_eq!(login.access(REQUEST_MARGIN).await.unwrap(), "access-2");
        }
        assert_eq!(openai.asked(TOKEN).len(), 1);
    }
    /// OpenAI names a time for the next renewal, but it takes one right after the sign-in too: so it answered on 2026-12-23.
    #[tokio::test]
    async fn an_access_that_is_refused_or_over_is_renewed_at_once() {
        // The person took the app out of the settings of ChatGPT: the card says it now, not in an hour.
        let (_, openai, login) = store_at("refused-early", 3000, NOW, Some(NOW + 2640)).await;
        openai.answer(TOKEN, 400, json!({"error": "invalid_grant"}).to_string(), Duration::ZERO);
        assert_eq!(login.after_unauthorized("access-1").await.unwrap_err().kind, FailureKind::SignedOut);
        let (_, openai, login) = store_at("over-early", -10, NOW, Some(NOW + 40)).await;
        openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")), Duration::ZERO);
        assert_eq!(login.access(REQUEST_MARGIN).await.unwrap(), "access-2");
    }
    #[tokio::test]
    async fn the_time_of_the_next_renewal_is_read_in_every_form() {
        let at = NOW + 1800;
        let text = chrono::DateTime::from_timestamp(at, 0).unwrap().to_rfc3339();
        for (said, understood) in [
            (json!(at), Some(at)),
            (json!(at as f64 + 0.5), Some(at)),
            (json!(text), Some(at)),
            (json!(null), None),
            (json!("скоро"), None),
            // In milliseconds.
            (json!(at * 1000), None),
            // The clock of the computer is behind that of OpenAI: the access would end before its renewal.
            (json!(NOW + 3600), None),
            (json!(NOW + 3599), Some(NOW + 3599)),
        ] {
            let (folder, openai, login) = store("earliest", 60).await;
            let mut body: Value = serde_json::from_str(&renewed("access-2", None)).unwrap();
            body["earliest_refresh_at"] = said.clone();
            openai.answer(TOKEN, 200, body.to_string(), Duration::ZERO);
            login.access(REQUEST_MARGIN).await.unwrap();
            assert_eq!(saved(&folder).earliest_refresh_at, understood, "{said}");
        }
    }
    #[tokio::test]
    async fn a_check_renews_early_but_goes_on_with_an_access_that_outlives_a_request() {
        let (_, openai, login) = store("check", 200).await;
        assert_eq!(login.access(REQUEST_MARGIN).await.unwrap(), "access-1");
        assert!(openai.asked(TOKEN).is_empty(), "запросу хватает и двухсот секунд");
        // The renewal fails, and the old access still has time for a request.
        assert_eq!(login.access(CHECK_MARGIN).await.unwrap(), "access-1");
        assert_eq!(openai.asked(TOKEN).len(), 1);
        openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")), Duration::ZERO);
        assert_eq!(login.access(CHECK_MARGIN).await.unwrap(), "access-2");
        openai.answer(TOKEN, 400, json!({"error": "invalid_grant"}).to_string(), Duration::ZERO);
        assert_eq!(login.after_unauthorized("access-2").await.unwrap_err().kind, FailureKind::SignedOut);
    }
    #[tokio::test]
    async fn a_login_without_a_key_lives_to_its_end() {
        for (left, kind) in [(60, None), (-1, Some(FailureKind::SignedOut))] {
            let (folder, openai, login) = store("no-key", 60).await;
            login.replace(Record { refresh_token: None, ..record(left) });
            assert_eq!(login.renewal_in(), None);
            assert_eq!(login.access(REQUEST_MARGIN).await.err().map(|failure| failure.kind), kind);
            assert_eq!((signed_in(&login), saved(&folder).access_token.is_some()), (kind.is_none(), kind.is_none()));
            assert!(openai.asked(TOKEN).is_empty());
        }
        let (_, _openai, login) = store("no-key-401", 3000).await;
        login.replace(Record { refresh_token: None, ..record(3000) });
        assert_eq!(login.after_unauthorized("access-1").await.unwrap_err().kind, FailureKind::SignedOut);
    }
    #[tokio::test]
    async fn a_renewal_changes_only_the_login_it_was_asked_for() {
        let (folder, openai, login) = store("meanwhile", 60).await;
        openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")), Duration::from_millis(200));
        login.replace(Record { budget_confirmed: false, ..record(60) });
        let (renewal, ()) = tokio::join!(login.access(REQUEST_MARGIN), async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            login.confirm_budget().unwrap();
        });
        renewal.unwrap();
        let left = saved(&folder);
        assert!(left.budget_confirmed && left.refresh_token.as_deref() == Some("refresh-2"), "галочка не пропала");
        // Another login came while the old one was being renewed.
        openai.answer(TOKEN, 200, renewed("access-3", Some("refresh-3")), Duration::from_millis(200));
        let new = Record { subject: "subject-2".into(), access_token: Some("new".into()), refresh_token: Some("new-key".into()), ..record(3000) };
        let (renewal, ()) = tokio::join!(login.after_unauthorized("access-2"), async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            login.replace(new.clone());
        });
        assert_eq!(renewal.unwrap(), "new");
        assert!(saved(&folder) == new);
    }
    #[tokio::test]
    async fn a_login_the_disk_does_not_take_works_from_memory_and_is_saved_later() {
        let (folder, openai, login) = store("disk", 60).await;
        let file = folder.join("login.dat");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        openai.answer(TOKEN, 200, renewed("access-2", Some("refresh-2")), Duration::ZERO);
        assert_eq!(login.access(REQUEST_MARGIN).await.unwrap(), "access-2");
        assert!(login.login().unsaved);
        std::fs::remove_dir(&file).unwrap();
        login.access(REQUEST_MARGIN).await.unwrap();
        assert!(!login.login().unsaved && saved(&folder).refresh_token.as_deref() == Some("refresh-2"));
    }
    #[tokio::test]
    async fn the_next_run_reads_the_login_and_a_foreign_file_asks_to_sign_in() {
        let (folder, openai, _) = store("restart", 3000).await;
        let next = |folder: &Path| LoginStore::new(folder.into(), reqwest::Client::new(), openai.endpoints.clone(), Arc::new(|| NOW), Events::default());
        let login = next(&folder);
        assert!(!signed_in(&login), "до load файл не читается");
        login.load();
        assert!(signed_in(&login) && login.record().unwrap().budget_confirmed);
        std::fs::write(folder.join("login.dat"), b"broken").unwrap();
        let login = next(&folder);
        login.load();
        assert!(!signed_in(&login) && folder.join("login.dat").is_file());
        assert_eq!(login.confirm_budget().unwrap_err(), Failure::refused("Сначала войди в ChatGPT"));
    }
    #[tokio::test]
    async fn a_renewal_in_the_background_comes_five_minutes_before_the_end() {
        for (left, earliest, seconds) in [(3000, None, 2700), (200, None, 0), (-50, None, 0), (3000, Some(NOW + 2800), 2800), (3000, Some(NOW - 5), 2700)] {
            let (_, _openai, login) = store_at("background", left, NOW, earliest).await;
            assert_eq!(login.renewal_in(), Some(Duration::from_secs(seconds)), "{left} {earliest:?}");
        }
    }
    #[tokio::test]
    async fn every_renewal_is_reported_and_debug_output_shows_no_value() {
        let (folder, openai, _) = store("reported", 60).await;
        let events = Events::default();
        let told = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = told.clone();
        events.set(Arc::new(move |event| {
            let ProviderEvent::Renewed { failure, .. } = event else { panic!("{event:?}") };
            sink.lock().unwrap().push(failure.map(|failure| (failure.kind, failure.code)));
        }));
        let login = LoginStore::new(folder, reqwest::Client::new(), openai.endpoints.clone(), Arc::new(|| NOW), events);
        login.load();
        openai.answer(TOKEN, 503, "{}".into(), Duration::ZERO);
        openai.answer(TOKEN, 200, renewed("access-2", None), Duration::ZERO);
        let _ = login.access(REQUEST_MARGIN).await;
        login.access(REQUEST_MARGIN).await.unwrap();
        assert_eq!(*told.lock().unwrap(), [Some((FailureKind::Unavailable, Some("503".to_owned()))), None]);
        let shown = format!("{:?}", login.record());
        for secret in ["access-2", "refresh-1", "id-1", "subject-1", "person@", "urn:uuid"] {
            assert!(!shown.contains(secret), "{shown}");
        }
        assert!(shown.contains("refresh_token: true"), "{shown}");
    }

    #[test]
    fn each_refusal_of_openai_has_its_own_kind() {
        use FailureKind::*;
        use Purpose::*;
        let code = |code: &str| json!({"error": {"code": code}});
        let detail = json!({"detail": "Forbidden"});
        for purpose in [Check, Model] {
            for name in ["subscription_sharing_user_not_eligible", "subscription_sharing_route_not_supported", "chatpass_v2_scope_missing"] {
                let failure = refusal(purpose, 403, &code(name));
                assert_eq!((failure.kind, failure.code.as_deref()), (Unsuitable, Some(name)));
            }
            for (status, body) in [(403, &detail), (500, &detail), (503, &code("subscription_sharing_usage_unavailable"))] {
                assert_eq!(refusal(purpose, status, body).kind, Unavailable, "{status}");
            }
            // The login has just been renewed, and OpenAI still does not take it.
            assert_eq!(refusal(purpose, 401, &detail).kind, Unsuitable);
        }
        for purpose in [Check, Renewal, SignIn] {
            assert_eq!(refusal(purpose, 429, &detail).kind, Unavailable);
        }
        // A code that came too late says nothing about the login that was there.
        let late = refusal(SignIn, 400, &json!({"error": "invalid_grant"}));
        assert_eq!((late.kind, late.text.as_str(), late.code.as_deref()), (Unavailable, "OpenAI не завершила вход. Попробуй войти ещё раз", Some("invalid_grant")));
        for (status, body) in [(429, &code("subscription_sharing_usage_limit_exceeded")), (429, &detail), (400, &detail), (404, &detail)] {
            assert_eq!(refusal(Model, status, body).kind, Refused, "{status}");
        }
        // The words of OpenAI stay out, and so does a code that is not one.
        let spoken = refusal(Model, 400, &json!({"error": {"code": "person@example.invalid", "message": "person@example.invalid"}, "detail": "person@example.invalid"}));
        assert_eq!((spoken.text.as_str(), spoken.code.as_deref()), ("OpenAI отклонила запрос. Проверь выбранную модель", Some("400")));
    }
}
