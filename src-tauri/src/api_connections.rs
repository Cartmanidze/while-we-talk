//! The connections by a key: what the form of the window asks for, how it is tried and how it is kept.

use super::*;
use providers::api::{self, address, services, Api, Connection, Format};
use serde::{Deserialize, Serialize};

/// What stands in the fields of the form. The key is in it, so it has no `Debug`.
#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Draft {
    /// The connection that is changed. `None`: a new one.
    pub id: Option<u32>,
    pub service: String,
    pub name: String,
    /// Empty in a change: the one that is kept already.
    pub key: String,
    pub extra: String,
    pub address: String,
    /// `None`: the answers of the server tell.
    pub format: Option<Format>,
    pub window: Option<usize>,
}

/// The field of the form that an error belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Field {
    Key,
    Address,
    Extra,
    Format,
    Window,
    Model,
}

/// Why the form cannot go on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FormError {
    /// `None`: it is about no field.
    pub field: Option<Field>,
    pub text: String,
    /// For the journal: `text` may have the words of the service in it.
    #[serde(skip)]
    pub failure: Failure,
}
impl FormError {
    fn at(field: Field, text: impl Into<String>) -> Self {
        Self { field: Some(field), ..Self::from(text) }
    }
    /// The service has turned down `connection` with this `key`, or it is not there.
    fn of(failure: Failure, connection: &Connection, key: &str) -> Self {
        let about_key = failure.kind == FailureKind::SignedOut;
        let field = match failure.kind {
            _ if about_key => Some(Field::Key),
            _ if api::is_about_model(&failure) => Some(Field::Model),
            // The address of a service in the table is not for the person to mend.
            _ if connection.service().is_none() && api::is_about_address(&failure) => Some(Field::Address),
            _ => None,
        };
        let text = if about_key && key.is_empty() { "Сервер просит ключ. Вставь его".into() } else { failure.told() };
        Self { field, text, failure }
    }
}
impl<T: Into<String>> From<T> for FormError {
    fn from(text: T) -> Self {
        let failure = Failure::refused(text);
        Self { field: None, text: failure.told(), failure }
    }
}

/// Where the service was found and what it has: the second step of the form.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub format: Format,
    pub address: String,
    /// On this computer or in the network at home.
    pub near: bool,
    pub models: Vec<UiModel>,
}

/// A connection that is on the disk and at work.
#[derive(Debug)]
pub struct Kept {
    pub connection: Connection,
    pub is_new: bool,
    /// The settings as they were.
    pub before: Settings,
}
impl Kept {
    fn provider(&self) -> ProviderId {
        ProviderId::Api(self.connection.id)
    }
}

/// What the form asks for, after a look at its fields.
struct Wanted {
    /// Without a number while it is new.
    connection: Connection,
    /// What the person says about the format, or the end of the address.
    format: Option<Format>,
    /// `None`: the one that is kept already, and it may go to this server.
    key: Option<String>,
    /// The connection as it is now. `None`: there is none yet.
    saved: Option<Connection>,
}
impl Wanted {
    /// Another server or another part of it: its models are others too.
    fn moved(&self) -> bool {
        let differs = |saved: &Connection| saved.address != self.connection.address || saved.format != self.connection.format || saved.extra != self.connection.extra;
        self.saved.as_ref().is_some_and(differs)
    }
}

/// A name in signs. A longer one is cut.
const LONGEST_NAME: usize = 40;
/// Fewer tokens than that hold no conversation.
const LEAST_WINDOW: usize = 1024;

/// Everything that a change of the connections touches.
pub struct Desk<'a> {
    pub lock: &'a Mutex<()>,
    pub view: &'a Mutex<AppState>,
    pub links: &'a Mutex<Links>,
    pub turns: &'a Turns,
    pub providers: &'a Providers,
    pub store: &'a Store,
    pub settings_file: &'a Path,
    pub closing: &'a AtomicBool,
}
impl Desk<'_> {
    /// The models at the place that the form names. It costs nothing.
    pub async fn look_up(&self, draft: &Draft, cancel: &AtomicBool) -> Result<Place, FormError> {
        let wanted = self.read(draft, false)?;
        let key = self.key_of(&wanted)?;
        let found = api::look_up(&self.providers.api_net(), &wanted.connection, wanted.format, &key, cancel, self.closing).await;
        let found = found.map_err(|failure| FormError::of(failure, &wanted.connection, &key))?;
        let format = found.format.ok_or_else(|| FormError::at(Field::Format, "Не удалось узнать формат. Выбери его из списка"))?;
        let near = Connection { address: found.address.clone(), ..wanted.connection }.near();
        Ok(Place { format, address: found.address, near, models: found.models.into_iter().map(UiModel::from).collect() })
    }
    /// Asks the model one short question and keeps the connection if it has answered. A change of words alone asks nothing.
    pub async fn connect(&self, draft: &Draft, model: &str, cancel: &AtomicBool) -> Result<Kept, FormError> {
        let mut wanted = self.read(draft, true)?;
        let format = wanted.format.ok_or_else(|| FormError::at(Field::Format, "Выбери формат"))?;
        let model = model.trim();
        // The documents of Google name a model together with its folder.
        let is_google = matches!(format, Format::GoogleInteractions | Format::GoogleGenerate);
        let model = model.strip_prefix("models/").filter(|_| is_google).unwrap_or(model);
        if model.is_empty() {
            return Err(FormError::at(Field::Model, "Выбери модель или впиши её имя"));
        }
        let moved = wanted.moved();
        let same_model = wanted.saved.as_ref().is_some_and(|saved| saved.model.as_deref() == Some(model));
        if moved {
            wanted.connection.own_models.clear();
            wanted.connection.translation_model = None;
        }
        wanted.connection.model = Some(model.into());
        let client = if wanted.key.is_none() && same_model && !moved {
            None
        } else {
            let key = self.key_of(&wanted)?;
            Some(self.prove(&mut wanted.connection, model, &key, cancel).await?)
        };
        self.keep(wanted, moved, client, cancel)
    }
    /// Takes the connection and its key off the disk. Returns the settings as they were.
    pub fn disconnect(&self, provider: ProviderId) -> Result<Settings, String> {
        let ProviderId::Api(id) = provider else { return Err(providers::GONE.into()) };
        let take = |view: &mut AppState| {
            if view.busy {
                return Err(BUSY.into());
            }
            if !view.settings.has(provider) {
                return Err(providers::GONE.into());
            }
            view.settings.connections.retain(|known| known.id != id);
            if view.settings.last_service().is_none() {
                view.settings.nobody_answers();
            }
            Ok(())
        };
        // The key goes first: whatever the disk refuses after that, no key is left behind.
        let before = change_choice(self.lock, self.view, take, || self.store.forget_key(id).and_then(|()| self.write()))?;
        self.take_away(provider);
        Ok(before)
    }

    /// `found`: the address is from the first step, so its end is not cut off once more.
    fn read(&self, draft: &Draft, found: bool) -> Result<Wanted, FormError> {
        let settings = self.view.lock().unwrap().settings.clone();
        let saved = draft.id.map(|id| settings.connection(ProviderId::Api(id)).cloned().ok_or(providers::GONE)).transpose()?;
        // The service of a connection stays. One that this version does not know is like an address of one's own.
        let service = match &saved {
            Some(saved) => services::find(&saved.service).or(services::find(services::CUSTOM)),
            None => services::find(&draft.service),
        };
        let service = service.ok_or("Выбери сервис из списка")?;
        let own = service.id == services::CUSTOM;
        let extra = match address::part(&draft.extra) {
            _ if service.extra.is_none() => String::new(),
            Some(part) => part,
            None if draft.extra.trim().is_empty() => return Err(FormError::at(Field::Extra, "Без этого поля сервис не ответит")),
            None => return Err(FormError::at(Field::Extra, "Здесь бывают только латинские буквы, цифры и дефис")),
        };
        let found = found || saved.as_ref().is_some_and(|saved| saved.address == draft.address);
        let at_address = |text| FormError::at(Field::Address, text);
        let (address, format) = if !own {
            (String::new(), Some(service.format))
        } else if found {
            (address::whole(&draft.address).map_err(at_address)?, draft.format)
        } else {
            let own = address::own(&draft.address).map_err(at_address)?;
            (own.base, draft.format.or(own.hint))
        };
        if draft.window.is_some_and(|window| window < LEAST_WINDOW) {
            return Err(FormError::at(Field::Window, format!("Впиши число от {LEAST_WINDOW} или оставь поле пустым")));
        }
        let name = draft.name.split_whitespace().collect::<Vec<_>>().join(" ");
        let name = if !name.is_empty() { name.as_str() } else if own { "Своя модель" } else { service.name };
        let mut connection = Connection {
            name: name.chars().take(LONGEST_NAME).collect(),
            format: format.unwrap_or_default(),
            address,
            extra,
            window: draft.window,
            ..saved.clone().unwrap_or_else(|| Connection { service: service.id.into(), ..Connection::default() })
        }
        .settled();
        let server = |known: &Connection| known.url().map(|url| url.origin());
        let key = match &saved {
            _ if !draft.key.trim().is_empty() => Some(address::key(&draft.key).map_err(|text| FormError::at(Field::Key, text))?),
            Some(saved) if server(saved) == server(&connection) => None,
            Some(saved) if saved.keyed => return Err(FormError::at(Field::Key, "Это другой сервер. Вставь ключ для него")),
            _ if service.key => return Err(FormError::at(Field::Key, "Вставь ключ")),
            _ => Some(String::new()),
        };
        connection.keyed = key.as_ref().map_or(connection.keyed, |key| !key.is_empty());
        Ok(Wanted { connection, format, key, saved })
    }
    /// The key to try the service with: the new one or the one on the disk.
    fn key_of(&self, wanted: &Wanted) -> Result<String, FormError> {
        match (&wanted.key, &wanted.saved) {
            (None, Some(saved)) => self.store.key(saved).map_err(|text| FormError::at(Field::Key, text)),
            (key, _) => Ok(key.clone().unwrap_or_default()),
        }
    }
    /// Loads the list and asks the model one short question. `connection` gets what the service has told.
    async fn prove(&self, connection: &mut Connection, model: &str, key: &str, cancel: &AtomicBool) -> Result<Api, FormError> {
        let client = Api::new(self.providers.api_net(), Connection { model: None, translation_model: None, ..connection.clone() }, Ok(key.into()));
        let tried = async {
            let catalog = client.refresh(false, cancel, self.closing).await?;
            client.prove(model, cancel, self.closing).await?;
            Ok(catalog)
        };
        let catalog = tried.await.map_err(|failure| FormError::of(failure, connection, key))?;
        if !catalog.models.iter().any(|known| known.id == model) {
            connection.own_models.push(model.into());
        }
        connection.scope = client.connection().scope;
        Ok(client)
    }
    /// All or nothing: what the disk refuses leaves no trace. `client`: `None` if only words have changed.
    fn keep(&self, wanted: Wanted, moved: bool, client: Option<Api>, cancel: &AtomicBool) -> Result<Kept, FormError> {
        let Wanted { mut connection, key, saved, .. } = wanted;
        if cancel.load(Ordering::Acquire) || self.closing.load(Ordering::Acquire) {
            return Err(FormError::of(Failure::cancelled(), &connection, ""));
        }
        let is_new = saved.is_none();
        if is_new {
            connection.id = self.store.next();
            // Whoever chooses it finds it whole.
            self.put(&connection, client.as_ref());
        }
        let (id, provider) = (connection.id, ProviderId::Api(connection.id));
        let old_key = saved.and_then(|saved| self.store.key(&saved).ok()).unwrap_or_default();
        let put = |view: &mut AppState| {
            connection.name = free_name(&connection.name, &view.settings, provider);
            if is_new {
                view.settings.connections.push(connection.clone());
                view.providers.add(provider);
                return if chosen_service(&view.settings).is_none() { put_service(view, Some(provider), None) } else { Ok(()) };
            }
            if view.busy {
                return Err(BUSY.into());
            }
            let known = view.settings.connection_mut(provider).ok_or(providers::GONE)?;
            if !moved {
                // It has a command of its own, which does not wait for the form.
                connection.translation_model = known.translation_model.clone();
            }
            *known = connection.clone();
            Ok(())
        };
        // The old key goes before the list and the new one comes after it: whenever the app is killed, no key lies beside a server it is not for.
        let persist = || {
            key.as_ref().map_or(Ok(()), |_| self.store.forget_key(id))?;
            self.write()?;
            key.as_ref().map_or(Ok(()), |key| self.store.keep_key(id, key))
        };
        let before = match change_choice(self.lock, self.view, put, persist) {
            Ok(before) => before,
            Err(error) => {
                if is_new {
                    self.take_away(provider);
                }
                if key.is_some() {
                    let _ = self.store.keep_key(id, &old_key);
                }
                return Err(error.into());
            }
        };
        self.put(&connection, client.as_ref());
        self.show(provider, client.is_some());
        Ok(Kept { connection, is_new, before })
    }
    fn write(&self) -> Result<(), String> {
        let settings = self.view.lock().unwrap().settings.clone();
        write_settings(self.settings_file, self.store, &settings)
    }
    /// The client and the turns of a connection. Without a new `client` the old one learns the new words.
    fn put(&self, connection: &Connection, client: Option<&Api>) {
        if let Some(client) = client.cloned().or_else(|| self.providers.api(connection.id).ok()) {
            client.set(connection.clone());
            self.providers.take_api(client);
        }
        self.turns.add(ProviderId::Api(connection.id), connection.alone());
    }
    /// `proved`: the model has just answered, and no check would say more than that.
    fn show(&self, provider: ProviderId, proved: bool) {
        let mut view = self.view.lock().unwrap();
        let card = view.providers.of_mut(provider);
        if proved {
            *card = ProviderState { loading: card.loading, ..ProviderState::default() };
        }
        // The person may have told the memory of the model.
        card.density = None;
        if let Ok(catalog) = self.providers.catalog_snapshot(provider) {
            show_catalog(card, catalog);
        }
        let mut links = self.links.lock().unwrap();
        let link = links.of(provider);
        if proved {
            link.start_over(None);
            let check = link.check_started(false);
            link.check_done(&check, Ok(()), Instant::now());
        } else {
            link.check_now(Instant::now());
        }
    }
    /// Nothing in the app knows the connection any more.
    fn take_away(&self, provider: ProviderId) {
        self.turns.remove(provider);
        {
            let mut view = self.view.lock().unwrap();
            view.providers.remove(provider);
            self.links.lock().unwrap().forget(provider);
        }
        if let ProviderId::Api(id) = provider {
            self.providers.drop_api(id);
        }
    }
}

/// `wanted`, or with a number after it if another service is called so.
fn free_name(wanted: &str, settings: &Settings, own: ProviderId) -> String {
    let taken = |name: &String| settings.services().into_iter().any(|other| other != own && settings.title_of(other).to_lowercase() == name.to_lowercase());
    std::iter::once(wanted.to_owned()).chain((2..).map(|number| format!("{wanted} {number}"))).find(|name| !taken(name)).unwrap_or_default()
}

/// What the journal says about a try to find a service or to connect it.
fn attempt_details(draft: &Draft, took: Duration, result: Result<&Connection, &FormError>) -> Vec<(&'static str, String)> {
    let mut details = match result {
        Ok(connection) => connection_details(connection).to_vec(),
        // It comes from the window: only what is in the table goes on.
        Err(_) => vec![("вид", services::find(&draft.service).map_or("нет", |service| service.id).into())],
    };
    details.extend(outcome(Some(took), result.map(|_| ()).map_err(|error| &error.failure)));
    details
}

impl Backend {
    fn desk(&self) -> Desk<'_> {
        Desk {
            lock: &self.settings_lock,
            view: &self.view,
            links: &self.links,
            turns: &self.turns,
            providers: &self.providers,
            store: &self.connections,
            settings_file: &self.settings_file,
            closing: &self.closing,
        }
    }
    /// The form asks for something new: what it asked for before stops.
    fn new_api_try(&self) -> Arc<AtomicBool> {
        let cancel = Arc::new(AtomicBool::new(false));
        std::mem::replace(&mut *self.api_try.lock().unwrap(), cancel.clone()).store(true, Ordering::Release);
        cancel
    }
}

/// The services for the form, part after part.
#[tauri::command]
pub fn api_services() -> &'static [services::Service] {
    services::all()
}

/// "Дальше" in the form.
#[tauri::command]
pub async fn look_up_api(draft: Draft, backend: State<'_, Arc<Backend>>) -> Result<Place, FormError> {
    let (cancel, started) = (backend.new_api_try(), Instant::now());
    let result = backend.desk().look_up(&draft, &cancel).await;
    if let Err(error) = &result {
        journal::write(journal::Part::Connection, "поиск моделей", &attempt_details(&draft, started.elapsed(), Err(error)));
    }
    result
}

/// "Подключить" and "Сохранить" in the form. What went wrong shows there and not in the red bar. Returns whose row to open.
#[tauri::command]
pub async fn connect_api(draft: Draft, model: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<ProviderId, FormError> {
    let this = backend.inner();
    let (cancel, started) = (this.new_api_try(), Instant::now());
    let changed = draft.id.map(ProviderId::Api);
    let turn = if let Some(provider) = changed {
        this.begin_provider(provider)?;
        this.emit(&app);
        Some(this.hold_service(provider).await)
    } else {
        this.refuse_during_answer(&this.view.lock().unwrap())?;
        None
    };
    let result = this.desk().connect(&draft, &model, &cancel).await;
    if let Some(provider) = changed {
        this.view.lock().unwrap().providers.of_mut(provider).loading = false;
    }
    let details = attempt_details(&draft, started.elapsed(), result.as_ref().map(|kept| &kept.connection));
    journal::write(journal::Part::Connection, if changed.is_some() { "изменение" } else { "новое подключение" }, &details);
    if let Ok(kept) = &result {
        this.take_choice(&kept.before);
        if kept.is_new {
            // Nobody answered before, so it has been chosen.
            if chosen_service(&kept.before).is_none() {
                this.journal_choice(Some(kept.provider()));
            }
            spawn_checks(this.clone(), app.clone(), kept.provider());
        }
    }
    drop(turn);
    this.show_links(&app);
    result.map(|kept| kept.provider())
}

/// The form is closed: what it has begun stops, and nothing of that is kept.
#[tauri::command]
pub fn cancel_api_check(backend: State<'_, Arc<Backend>>) {
    backend.new_api_try();
}

/// "Отключить". The key goes from this computer.
#[tauri::command]
pub async fn disconnect_api(provider: ProviderId, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    let this = backend.inner();
    this.begin_provider(provider)?;
    this.emit(&app);
    let turn = this.hold_service(provider).await;
    let result = this.desk().disconnect(provider).map_err(Failure::refused);
    journal::write(journal::Part::Connection, "отключение", &outcome_details(provider, None, result.as_ref().map(|_| ())));
    if let Ok(before) = &result {
        this.take_choice(before);
    }
    drop(turn);
    this.end_provider(&app, provider, result.map(drop))
}

/// Where the person gets the key and sees what was spent. Only a page of the table opens.
#[tauri::command]
pub fn open_api_page(service: String, app: tauri::AppHandle) -> Result<(), String> {
    let page = services::find(&service).and_then(|service| service.page).ok_or("У этого сервиса нет известной страницы")?;
    app.opener().open_url(page, None::<&str>).map_err(|_| "Не удалось открыть страницу сервиса".into())
}

#[cfg(test)]
#[path = "api_connections_tests.rs"]
mod tests;
