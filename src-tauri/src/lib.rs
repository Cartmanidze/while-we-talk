mod audio;
mod core;
mod providers;
mod transcription;
mod rooms;
mod session;
mod context;
mod window_appearance;
mod hotkeys;
mod screenshot;
mod translation;

use crate::core::*;
use providers::{Catalog, ProviderEvent, ProviderId, Providers};
use std::{collections::HashMap, fs, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering}}, time::Instant};
use tauri::{Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;
use transcription::Transcriber;
use session::RoomSession;
use translation::{Outcome, TranslationView};
use tauri_plugin_global_shortcut::GlobalShortcutExt;

struct Backend {
    view: Mutex<AppState>,
    emit_lock: Mutex<()>,
    session: Arc<Mutex<RoomSession>>,
    /// Who talks to each service now: an answer, a change of connection or translation.
    turns: Turns,
    providers: Arc<Providers>,
    transcriber: Mutex<Option<Transcriber>>,
    capture_stop: Mutex<Option<audio::CaptureStop>>,
    capture_cancel: Mutex<Option<Arc<AtomicBool>>>,
    answer_cancel: Mutex<Arc<AtomicBool>>,
    login_cancel: Mutex<HashMap<ProviderId, Arc<AtomicBool>>>,
    closing: Arc<AtomicBool>,
    close_requested: AtomicBool,
    menu_requests: AtomicU64,
    audio_generation: AtomicU64,
    audio_initializing: AtomicBool,
    audio_init_threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
    settings_file: PathBuf,
    settings_lock: Mutex<()>,
    worker_path: PathBuf,
    /// A screenshot is being taken: a second press of the keys waits for it to finish.
    screenshot_busy: AtomicBool,
}

impl Backend {
    fn snapshot(&self) -> AppState { self.view.lock().unwrap().clone() }
    fn emit(&self, app: &tauri::AppHandle) {
        let _ordered = self.emit_lock.lock().unwrap();
        if !self.closing.load(Ordering::Acquire) { let _ = app.emit("app-state", self.snapshot()); }
    }
    fn clients(&self) -> Arc<Providers> { self.providers.clone() }
    fn sync_room(&self, session: &RoomSession) {
        let mut view = self.view.lock().unwrap();
        if let Some(room) = session.room.as_ref() {
            view.active_room_id = Some(room.id.clone());
            view.room_title = room.title.clone();
            view.room_summary = room.summary.clone();
            view.summary_stale = !room.summary.trim().is_empty() && room.summary_through < room.entries.len();
            view.history_total = room.entries.len();
            let start = room.entries.len().saturating_sub(view.history_limit);
            view.transcript = room.entries[start..].to_vec();
            view.rooms.retain(|r| r.id != room.id);
            view.rooms.push(room.info());
            view.rooms.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.updated_at.cmp(&a.updated_at)));
            view.room_language = room.language; view.room_translate = room.translate;
            view.translation = session.translation_view();
            view.room_prep = room.prep.clone();
        } else {
            view.active_room_id = None; view.room_title.clear(); view.room_summary.clear();
            view.summary_stale = false; view.history_total = 0; view.history_limit = 200;
            view.transcript.clear(); view.answer = AnswerState::default(); view.focus_entry_id = None;
            view.room_language = SpeechLanguage::default(); view.room_translate = false;
            view.translation = TranslationView::default();
            view.room_prep = RoomPrep::default();
        }
    }
    fn sync_saved_room<T>(&self, session: &RoomSession, result: Result<T, String>) -> Result<T, String> {
        self.sync_room(session);
        if result.is_err() {
            if let Ok((_, recoveries)) = session.store.list_available() {
                self.view.lock().unwrap().room_recoveries = recoveries;
            }
        }
        result
    }
    fn refresh_room_lists(&self, session: &RoomSession) {
        let rooms = session.store.list_available();
        let trash = session.store.trash_list();
        let mut view = self.view.lock().unwrap();
        let mut errors = Vec::new();
        match rooms { Ok((rooms, recoveries)) => { view.rooms = rooms; view.room_recoveries = recoveries; }, Err(error) => errors.push(error) }
        match trash { Ok(rooms) => view.trash_rooms = rooms, Err(error) => errors.push(error) }
        if !errors.is_empty() { view.error = Some(errors.join("\n")); }
    }
    fn begin_room_change(&self) -> Result<(), String> {
        let mut view = self.view.lock().unwrap();
        if view.listening || view.busy || self.close_requested.load(Ordering::Acquire) || self.closing.load(Ordering::Acquire) {
            return Err("Останови расшифровку и дождись окончания запроса".into());
        }
        view.busy = true; view.error = None;
        Ok(())
    }
    fn fail(&self, app: &tauri::AppHandle, message: String) {
        self.view.lock().unwrap().error = Some(message);
        self.emit(app);
    }
    // The caller holds settings_lock from the settings mutation through persistence or rollback.
    fn persist_unlocked(&self) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&self.view.lock().unwrap().settings).map_err(|_| "Не удалось подготовить настройки")?;
        let temp = self.settings_file.with_extension("tmp");
        fs::write(&temp, bytes).map_err(|_| "Не удалось сохранить настройки")?;
        fs::rename(temp, &self.settings_file).map_err(|_| "Не удалось заменить файл настроек".to_string())
    }
    fn provider_ui(view: &mut AppState, provider: ProviderId) -> &mut ProviderState {
        match provider { ProviderId::Chatgpt => &mut view.providers.chatgpt, ProviderId::Antigravity => &mut view.providers.antigravity, ProviderId::Claude => &mut view.providers.claude }
    }
    fn begin_provider(&self, provider: ProviderId) -> Result<(), String> {
        let mut view = self.view.lock().unwrap();
        if view.busy || self.close_requested.load(Ordering::Acquire) || self.closing.load(Ordering::Acquire) { return Err("Дождись ответа или отмени его".into()); }
        let state = Self::provider_ui(&mut view, provider);
        if state.loading { return Err("Подключение уже обновляется".into()); }
        state.loading = true; state.status = "Проверяю подключение…".into();
        view.error = None;
        Ok(())
    }
    fn apply_catalog(&self, provider: ProviderId, catalog: Catalog) {
        show_catalog(Self::provider_ui(&mut self.view.lock().unwrap(), provider), provider, catalog);
    }
    /// A translation request was refused: the card of its service shows what the refusal changed in the connection.
    fn translation_refused(&self, provider: ProviderId) {
        let Ok(catalog) = self.clients().catalog_snapshot(provider) else { return };
        show_translation_refusal(Self::provider_ui(&mut self.view.lock().unwrap(), provider), provider, catalog);
    }
    fn provider_failed(&self, app: &tauri::AppHandle, provider: ProviderId, error: String) {
        if let Ok(catalog) = self.clients().catalog_snapshot(provider) { self.apply_catalog(provider, catalog); }
        let mut view = self.view.lock().unwrap();
        let p = Self::provider_ui(&mut view, provider);
        p.loading = false; p.status = error.clone(); view.error = Some(error);
        drop(view); self.emit(app);
    }
    fn begin_login(&self, provider: ProviderId) -> Result<Arc<AtomicBool>, String> {
        self.begin_provider(provider)?;
        let cancel = Arc::new(AtomicBool::new(self.closing.load(Ordering::Acquire) || self.close_requested.load(Ordering::Acquire)));
        self.login_cancel.lock().unwrap().insert(provider, cancel.clone());
        Self::provider_ui(&mut self.view.lock().unwrap(), provider).auth_pending = true;
        Ok(cancel)
    }
    fn finish_login(&self, app: &tauri::AppHandle, provider: ProviderId, cancel: &Arc<AtomicBool>, result: Result<Catalog, String>) {
        { let mut logins = self.login_cancel.lock().unwrap();
          if logins.get(&provider).is_some_and(|active| Arc::ptr_eq(active, cancel)) { logins.remove(&provider); } }
        if result.is_err() || cancel.load(Ordering::Acquire) {
            if let Ok(catalog) = self.clients().catalog_snapshot(provider) { self.apply_catalog(provider, catalog); }
        }
        if cancel.load(Ordering::Acquire) || self.closing.load(Ordering::Acquire) {
            let mut view = self.view.lock().unwrap(); let state = Self::provider_ui(&mut view, provider);
            state.auth_pending = false; state.loading = false; state.status = "Вход отменён".into();
        } else { match result {
            Ok(catalog) => self.apply_catalog(provider, catalog),
            Err(error) => { let mut view = self.view.lock().unwrap(); let state = Self::provider_ui(&mut view, provider);
                state.auth_pending = false; state.loading = false; state.status = error.clone(); view.error = Some(error); }
        }}
        self.emit(app);
    }
    async fn preferred(&self, provider: ProviderId, mut catalog: Catalog) -> Result<Catalog, String> {
        let wanted = { let view = self.view.lock().unwrap(); match provider {
            ProviderId::Chatgpt => view.settings.chatgpt_model.clone(),
            ProviderId::Antigravity => view.settings.antigravity_model.clone(),
            ProviderId::Claude => view.settings.claude_model.clone(),
        }};
        if let Some(model) = wanted {
            if catalog.models.iter().any(|item| item.id == model) {
                if catalog.selected.as_deref() != Some(&model) {
                    catalog = self.clients().select_model(provider, &model).await?;
                }
            } else {
                // A saved model can disappear; the UI must require a new explicit choice.
                catalog.selected = None;
            }
        }
        Ok(catalog)
    }
    fn prepare_audio(self: &Arc<Self>, app: tauri::AppHandle) {
        let mut workers = self.audio_init_threads.lock().unwrap();
        if self.closing.load(Ordering::Acquire) || self.audio_initializing.swap(true, Ordering::AcqRel) { return; }
        workers.retain(|worker| !worker.is_finished());
        let generation = self.audio_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let this = self.clone();
        let worker = std::thread::spawn(move || {
            let prepared = (|| -> Result<(Transcriber, String), String> {
                let devices = audio::enumerate_devices()?;
                // The saved choice stays empty while the user has not picked a device: an
                // empty choice follows the system, a stored one would freeze it.
                let settings = { let mut view = this.view.lock().unwrap(); view.devices = devices.into(); view.settings.clone() };
                this.emit(&app);
                let mut engine = Transcriber::new(Path::new(&settings.python_path), &this.worker_path, Path::new(&settings.cuda_lib_path), &settings.whisper_model)?;
                let model = engine.warmup()?.model;
                Ok((engine, model))
            })();
            if generation != this.audio_generation.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire) {
                this.audio_initializing.store(false, Ordering::Release); return;
            }
            match prepared {
                Ok((engine, model)) => {
                    let notice = engine.notice().map(str::to_owned);
                    *this.transcriber.lock().unwrap() = Some(engine);
                    this.view.lock().unwrap().recognition_ready(&model, notice);
                }
                Err(error) => {
                    let mut view = this.view.lock().unwrap();
                    view.audio_ready = false; view.audio_status = "Не удалось запустить распознавание".into(); view.error = Some(error);
                }
            }
            this.audio_initializing.store(false, Ordering::Release);
            this.emit(&app);
        });
        workers.push(worker);
    }
    /// Ctrl+Alt+S: a picture of the screen goes into the open room, then the window comes forward.
    fn take_screenshot(&self, app: &tauri::AppHandle) {
        if self.screenshot_busy.swap(true, Ordering::AcqRel) { return; }
        let result = (|| -> Result<(), String> {
            if self.session.lock().unwrap().room.is_none() {
                return Err("Чтобы сохранить снимок экрана, открой комнату или создай новую: Ctrl+Alt+N".into());
            }
            let png = screenshot::take()?;
            let mut session = self.session.lock().unwrap();
            if self.closing.load(Ordering::Acquire) { return Ok(()); }
            let saved = session.add_screenshot(&png);
            self.sync_saved_room(&session, saved)
        })();
        self.screenshot_busy.store(false, Ordering::Release);
        if self.closing.load(Ordering::Acquire) || self.close_requested.load(Ordering::Acquire) { return; }
        match result.and_then(|()| show_main_window(app)) {
            Ok(()) => self.emit(app),
            Err(error) => { let _ = show_main_window(app); self.fail(app, error); }
        }
    }
    fn stop_capture(&self) {
        if let Some(cancel) = self.capture_cancel.lock().unwrap().as_ref() { cancel.store(true, Ordering::Release); }
        if let Some(stop) = self.capture_stop.lock().unwrap().as_ref() { stop.request_stop(); }
    }
    fn shutdown(&self) {
        self.closing.store(true, Ordering::Release);
        self.audio_generation.fetch_add(1, Ordering::AcqRel);
        self.answer_cancel.lock().unwrap().store(true, Ordering::Release);
        for cancel in self.login_cancel.lock().unwrap().values() { cancel.store(true, Ordering::Release); }
        self.stop_capture();
        let workers = std::mem::take(&mut *self.audio_init_threads.lock().unwrap());
        for worker in workers { let _ = worker.join(); }
        self.transcriber.lock().unwrap().take();
        let clients = self.clients();
        tauri::async_runtime::block_on(clients.shutdown());
    }
}

/// The card of a service as its connection is now.
fn show_catalog(state: &mut ProviderState, provider: ProviderId, catalog: Catalog) {
    state.models = catalog.models.into_iter().map(|m| UiModel { id: m.id, name: m.name, context_window: m.context_window }).collect();
    state.selected_model = catalog.selected;
    state.connected = catalog.connected;
    state.budget_confirmed = catalog.budget_confirmed;
    state.catalog_source = catalog.catalog_source;
    state.loading = false; state.auth_pending = false;
    state.status = if !state.connected { "Нужно войти".into() }
    else if !state.budget_confirmed && provider != ProviderId::Antigravity { "Ты вошёл в аккаунт. Проверь лимиты подписки.".into() }
    else if !state.models.is_empty() {
        format!("Моделей: {} · {}", state.models.len(), if state.selected_model.is_some() { "готово" } else { "выбери модель" })
    } else if state.connected { "Подключение есть. Обнови список моделей.".into() }
    else { "Подключи сервис".into() };
}

/// A refused translation shows on the card as a refused answer does: an expired login asks to sign in again,
/// paid usage asks to check the limits. A login or a check of the connection that owns the card now is left alone.
fn show_translation_refusal(state: &mut ProviderState, provider: ProviderId, catalog: Catalog) {
    if !state.loading && !state.auth_pending { show_catalog(state, provider, catalog); }
}

fn provider_id(name: &str) -> Result<ProviderId, String> {
    match name { "chatgpt" => Ok(ProviderId::Chatgpt), "antigravity" => Ok(ProviderId::Antigravity), "claude" => Ok(ProviderId::Claude), _ => Err("Неизвестный сервис".into()) }
}

/// Whose turn it is to talk to a service. Translation waits for answers and for changes of a connection.
#[derive(Clone)]
struct Turns {
    session: Arc<Mutex<RoomSession>>,
    gates: [Arc<tokio::sync::Mutex<()>>; 3],
    wake: Arc<tokio::sync::Notify>,
}

impl Turns {
    fn new(session: Arc<Mutex<RoomSession>>) -> Self {
        Self { session, gates: std::array::from_fn(|_| Arc::new(tokio::sync::Mutex::new(()))), wake: Arc::new(tokio::sync::Notify::new()) }
    }
    fn gate(&self, provider: ProviderId) -> Arc<tokio::sync::Mutex<()>> {
        self.gates[match provider { ProviderId::Chatgpt => 0, ProviderId::Antigravity => 1, ProviderId::Claude => 2 }].clone()
    }
    /// Pauses translation for `provider`, cancels its running request (it goes again later) and waits until the service is free.
    async fn hold(&self, provider: ProviderId) -> Hold {
        self.session.lock().unwrap().translator.pause(provider);
        // Made before the wait: a wait that is dropped still lifts the pause.
        let mut hold = Hold { turns: self.clone(), provider, gate: None };
        hold.gate = Some(self.gate(provider).lock_owned().await);
        hold
    }
    /// The service for one translation request, unless an answer or a change of connection holds it.
    fn try_translation(&self, provider: ProviderId) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        self.gate(provider).try_lock_owned().ok()
    }
}

/// An answer or a change of connection owns `provider` while this lives. It is made before any lock
/// of the session, so it goes after it: going, it locks the session to lift the pause.
struct Hold { turns: Turns, provider: ProviderId, gate: Option<tokio::sync::OwnedMutexGuard<()>> }

impl Drop for Hold {
    fn drop(&mut self) {
        self.gate.take();
        self.turns.session.lock().unwrap_or_else(std::sync::PoisonError::into_inner).translator.unpause(self.provider);
        self.turns.wake.notify_one();
    }
}

/// The model that translates for `provider`. None: its model for answers.
fn translation_model(settings: &Settings, provider: ProviderId) -> Option<String> {
    match provider {
        ProviderId::Chatgpt => settings.chatgpt_translation_model.clone(),
        ProviderId::Antigravity => settings.antigravity_translation_model.clone(),
        ProviderId::Claude => settings.claude_translation_model.clone(),
    }
}

fn translation_model_slot(settings: &mut Settings, provider: ProviderId) -> &mut Option<String> {
    match provider {
        ProviderId::Chatgpt => &mut settings.chatgpt_translation_model,
        ProviderId::Antigravity => &mut settings.antigravity_translation_model,
        ProviderId::Claude => &mut settings.claude_translation_model,
    }
}

/// The six model choices, for answers and for translation, have commands of their own: they always come from `current`.
fn keep_model_choices(new: &mut Settings, current: &Settings) {
    new.chatgpt_model = current.chatgpt_model.clone();
    new.antigravity_model = current.antigravity_model.clone();
    new.claude_model = current.claude_model.clone();
    new.chatgpt_translation_model = current.chatgpt_translation_model.clone();
    new.antigravity_translation_model = current.antigravity_translation_model.clone();
    new.claude_translation_model = current.claude_translation_model.clone();
}

/// Translates the phrases of the open room in the background: one request at a time, while the service is free.
fn spawn_translation(this: Arc<Backend>, app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            this.turns.wake.notified().await;
            while !this.closing.load(Ordering::Acquire) {
                let (provider, model) = {
                    let view = this.view.lock().unwrap();
                    let Ok(provider) = provider_id(&view.settings.provider) else { break };
                    (provider, translation_model(&view.settings, provider))
                };
                // An answer or a change of connection holds the service: its end wakes translation again.
                let Some(gate) = this.turns.try_translation(provider) else { break };
                let batch = {
                    let mut session = this.session.lock().unwrap();
                    let batch = session.next_translation(provider);
                    this.sync_room(&session);
                    batch
                };
                this.emit(&app);
                let Some(batch) = batch else { break };
                let reply = this.clients().translate(batch.provider, model.as_deref(), translation::INSTRUCTIONS, &batch.prompt, batch.cancel.clone()).await;
                drop(gate);
                if this.closing.load(Ordering::Acquire) { return; }
                // A request cancelled for an answer is no refusal: the card stays as it is.
                if reply.is_err() && !batch.cancel.load(Ordering::Acquire) { this.translation_refused(batch.provider); }
                let outcome = match reply { Ok(reply) => Outcome::Reply(reply), Err(error) => Outcome::Failed(error) };
                let finished = {
                    let mut session = this.session.lock().unwrap();
                    let finished = session.finish_translation(&batch, outcome);
                    this.sync_saved_room(&session, finished)
                };
                match finished {
                    Ok(retry) => {
                        this.emit(&app);
                        if let Some(pause) = retry { tokio::time::sleep(pause).await; }
                    }
                    Err(error) => this.fail(&app, error),
                }
            }
        }
    });
}

/// A change in the header of the open room. Refused while the window closes.
fn change_room(app: &tauri::AppHandle, this: &Backend, change: impl FnOnce(&mut RoomSession) -> Result<(), String>) -> Result<(), String> {
    if this.close_requested.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire) { return Err("Окно закрывается".into()); }
    let result = {
        let mut session = this.session.lock().unwrap();
        let changed = change(&mut session);
        this.sync_saved_room(&session, changed)
    };
    this.emit(app);
    this.turns.wake.notify_one();
    result
}

#[tauri::command]
fn set_room_language(room_id: String, language: SpeechLanguage, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    change_room(&app, &backend, |session| session.set_language(&room_id, language))
}

#[tauri::command]
fn set_room_translation(room_id: String, translate: bool, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    change_room(&app, &backend, |session| session.set_translate(&room_id, translate))
}

/// Saves the preparation of the open room. Allowed during capture and answers: an answer already
/// on its way keeps the preparation it started with, and the next one reads the new one.
#[tauri::command]
fn set_room_prep(room_id: String, prep: RoomPrep, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    change_room(&app, &backend, |session| session.set_prep(&room_id, prep))
}

/// «Продолжить» after translation stopped.
#[tauri::command]
fn continue_translation(room_id: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    change_room(&app, &backend, |session| session.resume_translation(&room_id))
}

/// «Перевести»: the phrases left without a translation.
#[tauri::command]
fn translate_missed(room_id: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    change_room(&app, &backend, |session| session.translate_missed(&room_id))
}

/// The model that translates in `provider`. `model_id: None` means «Как для ответов».
#[tauri::command]
fn select_translation_model(provider: ProviderId, model_id: Option<String>, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    if backend.close_requested.load(Ordering::Acquire) || backend.closing.load(Ordering::Acquire) { return Err("Окно закрывается".into()); }
    let write = backend.settings_lock.lock().unwrap();
    let previous = {
        let mut view = backend.view.lock().unwrap();
        if let Some(id) = &model_id {
            if !Backend::provider_ui(&mut view, provider).models.iter().any(|model| &model.id == id) {
                return Err("Модель отсутствует в каталоге. Обнови список моделей.".into());
            }
        }
        std::mem::replace(translation_model_slot(&mut view.settings, provider), model_id)
    };
    let saved = backend.persist_unlocked();
    if saved.is_err() { *translation_model_slot(&mut backend.view.lock().unwrap().settings, provider) = previous; }
    drop(write);
    backend.emit(&app);
    saved
}

#[tauri::command]
fn get_state(backend: State<'_, Arc<Backend>>) -> AppState { backend.snapshot() }

#[tauri::command]
fn dismiss_error(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) {
    backend.view.lock().unwrap().error = None; backend.emit(&app);
}

#[tauri::command]
fn start_listening(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    let this = backend.inner().clone();
    let cancel = {
        let mut view = this.view.lock().unwrap();
        if !view.audio_ready || view.listening || view.busy || this.close_requested.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire) { return Err("Дождись готовности распознавания и завершения текущего действия".into()); }
        if view.active_room_id.is_none() { return Err("Сначала создай или открой комнату".into()); }
        view.selected_devices()?;
        view.microphone_status = None; view.system_output_status = None;
        // An empty level means that the source has no device yet.
        view.levels = Levels { microphone: view.settings.mic_enabled.then_some(0.0), system: view.settings.system_enabled.then_some(0.0) };
        let cancel = Arc::new(AtomicBool::new(false));
        *this.capture_cancel.lock().unwrap() = Some(cancel.clone());
        view.listening = true; view.audio_status = "Включаю выбранные источники звука…".into(); view.error = None;
        cancel
    };
    this.emit(&app);
    std::thread::spawn(move || {
        let result = (|| -> Result<(), String> {
            // Systems without live device tracking read the current default as listening starts.
            #[cfg(not(windows))]
            if let Ok(devices) = audio::enumerate_devices() { this.view.lock().unwrap().devices = devices.into(); }
            let (mic, system) = {
                let mut view = this.view.lock().unwrap();
                let selected = view.selected_devices()?;
                // An enabled source that got no device keeps an empty level for the whole session.
                view.levels = Levels { microphone: selected.0.as_ref().map(|_| 0.0), system: selected.1.as_ref().map(|_| 0.0) };
                selected
            };
            let mut session = audio::start_capture(mic, system)?;
            *this.capture_stop.lock().unwrap() = Some(session.stop.clone());
            if cancel.load(Ordering::Acquire) { session.request_stop(); }
            else { this.view.lock().unwrap().audio_status = "Слушаю. Нажми «Получить ответ», когда понадобится ответ модели.".into(); this.emit(&app); }
            let mut last_level = Instant::now();
            let failure = Arc::new(Mutex::new(None::<String>));
            let (segments, pending) = std::sync::mpsc::sync_channel::<audio::AudioSegment>(6);
            let decoder_this = this.clone(); let decoder_app = app.clone();
            let decoder_stop = session.stop.clone(); let decoder_failure = failure.clone();
            let decoder = std::thread::spawn(move || {
                while let Ok(segment) = pending.recv() {
                    if decoder_this.closing.load(Ordering::Acquire) || decoder_failure.lock().unwrap().is_some() { continue; }
                    let hint = decoder_this.view.lock().unwrap().settings.whisper_hint.clone();
                    // The language is read for each phrase: the room may change it while listening.
                    let language = decoder_this.session.lock().unwrap().room.as_ref().map(|room| room.language).unwrap_or_default();
                    let result = decoder_this.transcriber.lock().unwrap().as_mut()
                        .ok_or_else(|| "Распознавание закрыто".to_string())
                        .and_then(|engine| engine.transcribe(&segment.samples, &hint, language));
                    match result {
                        Ok(result) if !result.text.trim().is_empty() => {
                            let source = match segment.source { audio::AudioSource::Microphone => "microphone", audio::AudioSource::System => "system" };
                            let text = if segment.unreliable { format!("{UNRELIABLE_MARK} {}", result.text) } else { result.text };
                            let mut room = decoder_this.session.lock().unwrap();
                            let saved = room.add_speech(source, &text, &result.language, segment.speech_end);
                            let saved = decoder_this.sync_saved_room(&room, saved); drop(room);
                            if let Err(error) = saved {
                                *decoder_failure.lock().unwrap() = Some(error);
                                decoder_stop.request_stop();
                            } else if saved == Ok(true) {
                                let mut view = decoder_this.view.lock().unwrap();
                                view.audio_status = format!("Последняя фраза появилась через {:.2} с", segment.speech_end.elapsed().as_secs_f64());
                                drop(view); decoder_this.emit(&decoder_app);
                                decoder_this.turns.wake.notify_one();
                            }
                        }
                        Ok(_) => {}
                        Err(error) => {
                            decoder_this.view.lock().unwrap().audio_ready = false;
                            *decoder_failure.lock().unwrap() = Some(error);
                            decoder_stop.request_stop();
                        }
                    }
                }
            });
            while let Ok(event) = session.receiver.recv() {
                match event {
                    audio::AudioEvent::Segment(segment) => {
                        if this.closing.load(Ordering::Acquire) { continue; }
                        if segment.sample_rate != audio::SAMPLE_RATE || segment.ready_at < segment.started_at {
                            *failure.lock().unwrap() = Some("Некорректный звуковой фрагмент".into()); session.stop.request_stop(); continue;
                        }
                        if segments.try_send(segment).is_err() {
                            *failure.lock().unwrap() = Some("Распознавание не успевает за звуком. Слушание остановлено.".into()); session.stop.request_stop();
                        }
                    }
                    audio::AudioEvent::Level { source, dbfs } => {
                        let level = 10.0_f32.powf(dbfs / 20.0).clamp(0.0, 1.0);
                        let mut view = this.view.lock().unwrap();
                        let slot = match source { audio::AudioSource::Microphone => &mut view.levels.microphone, audio::AudioSource::System => &mut view.levels.system };
                        // A source without a device stays empty until its device opens.
                        if slot.is_some() { *slot = Some(level); }
                        drop(view);
                        if last_level.elapsed().as_millis() >= 100 { last_level = Instant::now(); this.emit(&app); }
                    }
                    audio::AudioEvent::Error(error) => { *failure.lock().unwrap() = Some(error); session.stop.request_stop(); }
                    #[cfg(windows)]
                    audio::AudioEvent::Route { source, devices, status } => {
                        let level = if devices.is_empty() { None } else { Some(0.0) };
                        let mut view = this.view.lock().unwrap();
                        match source {
                            audio::AudioSource::Microphone => { view.microphone_status = Some(status); view.levels.microphone = level; }
                            audio::AudioSource::System => { view.system_output_status = Some(status); view.levels.system = level; }
                        }
                        drop(view); this.emit(&app);
                    }
                    audio::AudioEvent::Warning(message) => { this.view.lock().unwrap().error = Some(message); this.emit(&app); }
                    audio::AudioEvent::Stopped => break,
                }
            }
            let captured = session.join();
            drop(segments);
            decoder.join().map_err(|_| "Поток распознавания неожиданно завершился")?;
            captured?;
            if let Some(error) = failure.lock().unwrap().take() { return Err(error); }
            Ok(())
        })();
        *this.capture_stop.lock().unwrap() = None;
        *this.capture_cancel.lock().unwrap() = None;
        let mut view = this.view.lock().unwrap();
        view.listening = false; view.levels = Levels::default(); view.microphone_status = None; view.system_output_status = None;
        view.audio_status = "Расшифровка остановлена. Разговор сохранён.".into();
        if let Err(error) = result { view.error = Some(error); view.audio_status = "Расшифровка прервалась".into(); }
        drop(view); this.emit(&app);
        if this.close_requested.load(Ordering::Acquire) {
            if let Some(window) = app.get_webview_window("main") { let _ = window.close(); }
        }
    });
    Ok(())
}

/// Reads the device list again, for systems and moments where no notification arrives.
#[tauri::command]
async fn refresh_devices(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    let devices = tauri::async_runtime::spawn_blocking(audio::enumerate_devices).await
        .map_err(|_| "Не удалось обновить список устройств".to_string())??;
    backend.view.lock().unwrap().devices = devices.into();
    backend.emit(&app);
    Ok(())
}

#[tauri::command]
fn stop_listening(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) {
    backend.stop_capture();
    { let mut view = backend.view.lock().unwrap();
      if view.listening { view.audio_status = "Сохраняю последнюю фразу…".into(); } }
    backend.emit(&app);
}

#[tauri::command]
fn request_answer(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    begin_generation(app, backend.inner().clone(), false)
}

#[tauri::command]
fn summarize_room(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    begin_generation(app, backend.inner().clone(), true)
}

fn begin_generation(app: tauri::AppHandle, this: Arc<Backend>, summary: bool) -> Result<(), String> {
    let (provider, cancel, budget) = {
        let mut view = this.view.lock().unwrap();
        let provider = provider_id(&view.settings.provider)?;
        if view.busy || this.close_requested.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire) { return Err("Дождись окончания запроса".into()); }
        if view.active_room_id.is_none() || view.history_total == 0 { return Err("Сначала сохрани реплику или включи расшифровку".into()); }
        if summary && view.listening { return Err("Останови расшифровку, чтобы подвести итог".into()); }
        let selected = Backend::provider_ui(&mut view, provider);
        if selected.loading || selected.auth_pending { return Err("Дождись входа в выбранный сервис или выбери другой".into()); }
        let model = selected.selected_model.clone().ok_or("Выбери доступную модель")?;
        if provider == ProviderId::Chatgpt && (!selected.connected || !selected.budget_confirmed) { return Err("Подключи ChatGPT и подтверди лимит подписки".into()); }
        if provider == ProviderId::Claude && (!selected.connected || !selected.budget_confirmed) { return Err("Подключи Claude Code и подтверди отключение дополнительного использования".into()); }
        let budget = providers::input_budget(selected.models.iter().find(|m| m.id == model).and_then(|m| m.context_window));
        let cancel = Arc::new(AtomicBool::new(false));
        *this.answer_cancel.lock().unwrap() = cancel.clone();
        view.busy = true; view.summary_busy = summary; view.error = None;
        view.context_status = if summary { "Подвожу итог комнаты…" } else { "Собираю реплики для ответа…" }.into();
        if !summary { view.answer = AnswerState { model: Some(model), streaming: true, ..Default::default() }; }
        (provider, cancel, budget)
    };
    this.emit(&app);
    tauri::async_runtime::spawn(async move {
        // The answer owns the service: a translation request on its way is cancelled and goes again after it.
        let turn = this.turns.hold(provider).await;
        let stream_app = app.clone(); let stream_this = this.clone(); let stream_cancel = cancel.clone();
        let started = Instant::now();
        let on_delta: providers::DeltaSink = Arc::new(move |text| {
            if summary || stream_cancel.load(Ordering::Acquire) || stream_this.closing.load(Ordering::Acquire) { return; }
            let mut view = stream_this.view.lock().unwrap();
            if !text.is_empty() && view.answer.first_token_ms.is_none() { view.answer.first_token_ms = Some(started.elapsed().as_secs_f64() * 1000.0); }
            view.answer.text.push_str(&text); drop(view); stream_this.emit(&stream_app);
        });
        let result: Result<(), String> = async {
            let (room, store) = { let session = this.session.lock().unwrap(); (session.room.clone().ok_or("Комната не открыта")?, session.store.clone()) };
            // An answer shows the model the screenshots it has not seen; a summary works with the text.
            let (images, note, seen) = if summary { (Vec::new(), String::new(), false) } else { screenshots_for(&store, &room, provider) };
            let budget = budget.saturating_sub(images.len() * screenshot::BUDGET_PER_PICTURE + note.len() + 1);
            let (prompt, through) = prepare_context(&this, &app, provider, &cancel, budget, summary, room).await?;
            let prompt = context::with_task_note(&prompt, &note);
            check_generation(&this, &cancel)?;
            // Explicit room history is authoritative; CLI hidden history must not leak between tasks.
            this.clients().reset_context(provider).await?;
            check_generation(&this, &cancel)?;
            let answer = this.clients().answer(provider, &prompt, &images, on_delta, cancel.clone()).await?;
            check_generation(&this, &cancel)?;
            let mut session = this.session.lock().unwrap();
            check_generation(&this, &cancel)?;
            let saved = if summary {
                session.set_summary(answer.text, through)
            } else {
                // Screenshots taken while the answer was written come after `through` and wait for the next one.
                if seen { session.screenshots_shown(through); }
                let first_ms = this.view.lock().unwrap().answer.first_token_ms;
                session.add_answer(AnswerState { text: answer.text, model: Some(answer.model), streaming: false,
                    first_token_ms: first_ms, total_ms: Some(started.elapsed().as_secs_f64() * 1000.0) })
            };
            let saved = this.sync_saved_room(&session, saved);
            if !summary { if let Some(room) = &session.room { this.view.lock().unwrap().answer = room.answer.clone(); } }
            saved
        }.await;
        if result.is_err() {
            if let Ok(catalog) = this.clients().catalog_snapshot(provider) { this.apply_catalog(provider, catalog); }
        }
        drop(turn);
        // The successful save is the commit point; a later click cannot turn it into a cancellation.
        let cancelled = result.as_ref().err().is_some_and(|error| error == "Запрос отменён");
        let previous = if result.is_err() && !summary {
            Some(this.session.lock().unwrap().room.as_ref().map(|r| r.answer.clone()).unwrap_or_default())
        } else { None };
        let mut view = this.view.lock().unwrap();
        view.answer.streaming = false;
        view.busy = false; view.summary_busy = false;
        view.context_status = if cancelled { "Запрос отменён" }
            else if result.is_err() { "Запрос не завершён" } else { "История сохранена" }.into();
        if let Err(error) = result {
            if !cancelled { view.error = Some(error); }
        }
        if let Some(previous) = previous { view.answer = previous; }
        drop(view); this.emit(&app);
    });
    Ok(())
}

fn check_generation(this: &Backend, cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire) { Err("Запрос отменён".into()) } else { Ok(()) }
}

/// The unseen screenshots of `room` for an answer from `provider`: the pictures in base64, what the task says
/// about them, and whether the answer counts them as seen. A service without pictures sees none of them,
/// so they wait for one that does. A picture that cannot be read stays behind, so one lost file does not block every answer.
fn screenshots_for(store: &rooms::RoomStore, room: &rooms::Room, provider: ProviderId) -> (Vec<String>, String, bool) {
    use base64::Engine;
    let unseen = room.unseen_screenshots();
    if !providers::accepts_images(provider) {
        let places: Vec<usize> = unseen.iter().map(|(index, _)| *index).collect();
        return (Vec::new(), screenshot::note(&places, 0, false), false);
    }
    let (mut images, mut places) = (Vec::new(), Vec::new());
    for (index, name) in screenshot::chosen(&unseen) {
        if let Ok(bytes) = store.read_screenshot(&room.id, name) {
            images.push(base64::engine::general_purpose::STANDARD.encode(bytes));
            places.push(*index);
        }
    }
    let note = screenshot::note(&places, unseen.len() - places.len(), true);
    (images, note, true)
}

async fn prepare_context(this: &Arc<Backend>, app: &tauri::AppHandle, provider: ProviderId,
    cancel: &Arc<AtomicBool>, budget: usize, summary: bool, room: rooms::Room) -> Result<(String, usize), String> {
    let entry_count = room.entries.len();
    // `room` is the copy taken when the request began: an answer already on its way keeps the preparation it started with.
    let prepared = context::prepare_with(room.entries,
        context::MemoryCheckpoint { memory: room.memory, through: room.memory_through }, budget, summary, &room.prep,
        |chunk| {
            let this = this.clone(); let app = app.clone(); let cancel = cancel.clone();
            async move {
                check_generation(&this, &cancel)?;
                this.view.lock().unwrap().context_status = format!("Сжимаю историю · часть {}, реплика {} из {}", chunk.id,
                    (chunk.to_entry + usize::from(chunk.to_byte > 0)).min(entry_count), entry_count);
                this.emit(&app);
                this.clients().reset_context(provider).await?;
                check_generation(&this, &cancel)?;
                this.clients().answer(provider, &chunk.prompt, &[], Arc::new(|_| {}), cancel).await.map(|answer| answer.text)
            }
        },
        |checkpoint| {
            let mut session = this.session.lock().unwrap();
            check_generation(this, cancel)?;
            let saved = session.set_memory(checkpoint.memory, checkpoint.through);
            this.sync_saved_room(&session, saved)
        },
        || cancel.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire),
    ).await?;
    Ok((prepared.prompt, prepared.through))
}

#[tauri::command]
fn cancel_answer(backend: State<'_, Arc<Backend>>) {
    if backend.view.lock().unwrap().busy { backend.answer_cancel.lock().unwrap().store(true, Ordering::Release); }
}

#[tauri::command]
async fn create_room(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    switch_room(app, backend.inner().clone(), RoomTarget::New).await
}

/// «Новая комната с такой же подготовкой» in the open room `room_id`.
#[tauri::command]
async fn create_room_like(room_id: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    switch_room(app, backend.inner().clone(), RoomTarget::LikeOpen(room_id)).await
}

#[tauri::command]
async fn open_room(room_id: String, entry_id: Option<String>, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    switch_room(app, backend.inner().clone(), RoomTarget::Saved { id: room_id, entry_id }).await
}

/// Where a room change leads.
enum RoomTarget {
    /// An empty new room.
    New,
    /// A new room with the preparation and speech language of the open room with this id.
    LikeOpen(String),
    /// A saved room, shown from the entry a search found.
    Saved { id: String, entry_id: Option<String> },
}

async fn switch_room(app: tauri::AppHandle, this: Arc<Backend>, target: RoomTarget) -> Result<(), String> {
    this.begin_room_change()?; this.emit(&app);
    let result: Result<(), String> = async {
        let mut session = this.session.lock().unwrap();
        let (changed, entry_id) = match target {
            RoomTarget::New => (session.create(), None),
            RoomTarget::LikeOpen(id) => (session.create_like(&id), None),
            RoomTarget::Saved { id, entry_id } => (session.open(&id), entry_id),
        };
        this.sync_saved_room(&session, changed)?;
        let room = session.room.as_ref().unwrap();
        let matched = entry_id.as_ref().and_then(|id| room.entries.iter().position(|entry| &entry.id == id));
        { let mut view = this.view.lock().unwrap();
          view.history_limit = matched.map(|index| room.entries.len() - index).unwrap_or(200).max(200);
          view.focus_entry_id = if matched.is_some() { entry_id.clone() } else { None };
          if entry_id.is_some() && matched.is_none() { view.error = Some("Реплика из результата поиска больше не найдена. Обнови поиск.".into()); }
          view.answer = room.answer.clone();
          view.menu_request_id = 0;
          view.context_status = "История сохраняется целиком на этом компьютере".into(); }
        this.sync_room(&session);
        Ok(())
    }.await;
    this.view.lock().unwrap().busy = false;
    this.emit(&app); result
}

#[tauri::command]
fn rename_room(title: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.begin_room_change()?;
    let result = (|| {
        let mut session = backend.session.lock().unwrap();
        session.room.as_mut().ok_or("Комната не открыта")?.rename(&title)?;
        let saved = session.save(); backend.sync_saved_room(&session, saved)
    })();
    backend.view.lock().unwrap().busy = false; backend.emit(&app); result
}

#[tauri::command]
fn pin_room(room_id: String, pinned: bool, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.begin_room_change()?;
    let result = (|| {
        let mut session = backend.session.lock().unwrap();
        if session.room.as_ref().is_some_and(|r| r.id == room_id) {
            session.room.as_mut().unwrap().pinned = pinned;
            let saved = session.save(); backend.sync_saved_room(&session, saved)?;
        } else {
            let mut room = session.store.load(&room_id)?; room.pinned = pinned;
            session.store.save(&room)?;
            let (rooms, recoveries) = session.store.list_available()?;
            let mut view = backend.view.lock().unwrap(); view.rooms = rooms; view.room_recoveries = recoveries;
        }
        Ok(())
    })();
    backend.view.lock().unwrap().busy = false; backend.emit(&app); result
}

#[tauri::command]
fn add_message(text: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    if text.trim().is_empty() || text.len() > 1_000_000 || text.contains('\0') {
        return Err("Введи текст до 1 МБ без нулевых символов".into());
    }
    backend.begin_room_change()?;
    let result = {
        let mut session = backend.session.lock().unwrap();
        let saved = session.add_utterance("user", &text, Instant::now()).map(|_| ());
        backend.sync_saved_room(&session, saved)
    };
    backend.view.lock().unwrap().busy = false; backend.emit(&app); result
}

#[tauri::command]
fn load_more_history(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>, before: Option<usize>) -> Result<(), String> {
    { let mut view = backend.view.lock().unwrap();
      if view.listening || view.busy { return Err("Останови расшифровку и дождись окончания запроса".into()); }
      let first = view.history_total.saturating_sub(view.history_limit);
      let previous_page = before.unwrap_or(first).min(first).saturating_sub(200);
      view.history_limit = (view.history_total - previous_page).max(200); }
    backend.sync_room(&backend.session.lock().unwrap()); backend.emit(&app); Ok(())
}

/// The picture of a screenshot for the history, as an address the page can show.
#[tauri::command]
async fn read_screenshot(room_id: String, image: String, backend: State<'_, Arc<Backend>>) -> Result<String, String> {
    use base64::Engine;
    let store = backend.session.lock().unwrap().store.clone();
    tauri::async_runtime::spawn_blocking(move || store.read_screenshot(&room_id, &image)).await
        .map_err(|_| "Не удалось прочитать снимок экрана".to_string())?
        .map(|bytes| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

#[tauri::command]
fn export_room(room_id: String, backend: State<'_, Arc<Backend>>) -> Result<String, String> {
    let session = backend.session.lock().unwrap();
    if let Some(room) = session.room.as_ref().filter(|r| r.id == room_id) { return Ok(room.markdown()); }
    Ok(session.store.load(&room_id)?.markdown())
}

#[tauri::command]
fn trash_room(room_id: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.begin_room_change()?;
    let result = (|| {
        let mut session = backend.session.lock().unwrap();
        session.trash(&room_id)?;
        { let mut view = backend.view.lock().unwrap();
          view.rooms.retain(|room| room.id != room_id); view.room_recoveries.retain(|room| room.id != room_id);
          view.deletion_notice = Some(room_id); view.menu_request_id = 0; }
        backend.refresh_room_lists(&session);
        backend.sync_room(&session);
        Ok(())
    })();
    backend.view.lock().unwrap().busy = false; backend.emit(&app); result
}

#[tauri::command]
fn restore_room(room_id: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.begin_room_change()?;
    let result = (|| {
        let mut session = backend.session.lock().unwrap();
        session.restore(&room_id)?;
        { let mut view = backend.view.lock().unwrap();
          view.trash_rooms.retain(|room| room.id != room_id);
          if view.deletion_notice.as_deref() == Some(&room_id) { view.deletion_notice = None; } }
        backend.refresh_room_lists(&session);
        backend.sync_room(&session);
        Ok(())
    })();
    backend.view.lock().unwrap().busy = false; backend.emit(&app); result
}

#[tauri::command]
async fn search_rooms(query: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<Vec<rooms::RoomSearchHit>, String> {
    let store = backend.session.lock().unwrap().store.clone();
    let (hits, recoveries) = tauri::async_runtime::spawn_blocking(move || {
        let hits = store.search(&query)?;
        let (_, recoveries) = store.list_available()?;
        Ok::<_, String>((hits, recoveries))
    }).await.map_err(|_| "Не удалось закончить поиск. Попробуй ещё раз".to_string())??;
    apply_search_recoveries(&mut backend.view.lock().unwrap(), recoveries);
    backend.emit(&app);
    Ok(hits)
}

fn apply_search_recoveries(view: &mut AppState, mut recoveries: Vec<rooms::RoomRecoveryInfo>) {
    // A search can finish after the user has moved a room to trash.
    recoveries.retain(|room| !view.trash_rooms.iter().any(|deleted| deleted.id == room.id)
        && view.deletion_notice.as_deref() != Some(room.id.as_str()));
    view.room_recoveries = recoveries;
}

#[cfg(test)]
mod search_tests {
    use super::*;
    fn issue(id: &str) -> rooms::RoomRecoveryInfo {
        rooms::RoomRecoveryInfo { id: id.into(), primary_error: Some("Повреждён файл".into()), backup: None, backup_error: None, available: false }
    }
    #[test]
    fn late_search_does_not_restore_deleted_rooms_to_the_recovery_panel() {
        let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
        let deleted = "a".repeat(32); let just_deleted = "b".repeat(32); let retained = "c".repeat(32);
        let pending_result = vec![issue(&deleted), issue(&just_deleted), issue(&retained)];
        view.trash_rooms.push(rooms::RoomTrashInfo { id: deleted.clone(), title: "Удалённая комната".into(), deleted_at: "2026-11-17T00:00:00Z".into(), entry_count: None });
        // The newest deletion must also be hidden if refreshing the trash list failed.
        view.deletion_notice = Some(just_deleted);
        apply_search_recoveries(&mut view, pending_result);
        assert_eq!(view.room_recoveries.iter().map(|room| room.id.as_str()).collect::<Vec<_>>(), vec![retained.as_str()]);
        view.trash_rooms.clear(); view.deletion_notice = None;
        apply_search_recoveries(&mut view, vec![issue(&deleted)]);
        assert_eq!(view.room_recoveries[0].id, deleted);
    }
}

#[tauri::command]
fn recover_room(room_id: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.begin_room_change()?;
    let result: Result<(), String> = (|| {
        let mut session = backend.session.lock().unwrap();
        let recovery = session.recover(&room_id)?;
        let listing = session.store.list_available();
        let mut notice = "Комната восстановлена из резервной копии.".to_owned();
        if let Some(path) = recovery.preserved_path { notice.push_str(&format!(" Повреждённый файл сохранён: {path}.")); }
        if let Some(path) = recovery.preserved_memory_path { notice.push_str(&format!(" Несохранённый текст сохранён отдельно: {path}.")); }
        { let mut view = backend.view.lock().unwrap();
          view.room_recoveries.retain(|room| room.id != room_id);
          match listing { Ok((rooms, recoveries)) => { view.rooms = rooms; view.room_recoveries = recoveries; }, Err(error) => view.error = Some(error) }
          view.recovery_notice = Some(notice);
          view.history_limit = 200; view.answer = session.room.as_ref().map(|r| r.answer.clone()).unwrap_or_default(); }
        backend.view.lock().unwrap().focus_entry_id = None;
        backend.sync_room(&session);
        Ok(())
    })();
    backend.view.lock().unwrap().busy = false; backend.emit(&app); result
}


#[tauri::command]
fn connect_chatgpt(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    let cancel = backend.begin_login(ProviderId::Chatgpt)?; backend.emit(&app);
    let this = backend.inner().clone();
    tauri::async_runtime::spawn(async move {
        let _turn = this.turns.hold(ProviderId::Chatgpt).await;
        let open_error = Arc::new(Mutex::new(None::<String>));
        let event_error = open_error.clone(); let event_cancel = cancel.clone();
        let event_app = app.clone(); let event_this = this.clone();
        let emit: providers::EventSink = Arc::new(move |event| match event {
            ProviderEvent::AuthUrl { url } => {
                let result = if !url.starts_with("https://auth.openai.com/") { Err("Неверный адрес входа".to_string()) }
                    else { event_app.opener().open_url(url, None::<&str>).map_err(|error| format!("Не удалось открыть браузер: {error}")) };
                if let Err(error) = result {
                    *event_error.lock().unwrap() = Some(error.clone());
                    event_cancel.store(true, Ordering::Release); event_this.fail(&event_app, error);
                }
            }
            ProviderEvent::Authenticated { .. } => {
                let mut view = event_this.view.lock().unwrap();
                view.providers.chatgpt.connected = true; view.providers.chatgpt.status = "Ты вошёл в ChatGPT. Проверь лимит приложения.".into();
                drop(view); event_this.emit(&event_app);
            }
        });
        let result = this.clients().connect_chatgpt(emit, cancel.clone()).await
            .map_err(|error| open_error.lock().unwrap().take().unwrap_or(error));
        this.finish_login(&app, ProviderId::Chatgpt, &cancel, result);
    });
    Ok(())
}

#[tauri::command]
fn cancel_provider_login(provider: ProviderId, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) {
    let cancel = backend.login_cancel.lock().unwrap().get(&provider).cloned();
    let mut view = backend.view.lock().unwrap(); let state = Backend::provider_ui(&mut view, provider);
    cancel_login_wait(state, cancel.as_deref());
    drop(view); backend.emit(&app);
}

fn cancel_login_wait(state: &mut ProviderState, cancel: Option<&AtomicBool>) {
    if let Some(cancel) = cancel { cancel.store(true, Ordering::Release); state.status = "Отменяю ожидание входа…".into(); }
    else {
        state.auth_pending = false;
        // An external login wait does not own an in-flight catalog refresh.
        if !state.loading { state.status = "Вход отменён".into(); }
    }
}

#[tauri::command]
fn connect_provider(provider: ProviderId, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    if provider == ProviderId::Chatgpt { return connect_chatgpt(app, backend); }
    let this = backend.inner().clone();
    if provider == ProviderId::Claude {
        let cancel = this.begin_login(provider)?; this.emit(&app);
        tauri::async_runtime::spawn(async move {
            let _turn = this.turns.hold(provider).await;
            let result = match this.clients().login_claude(cancel.clone()).await {
                Ok(catalog) => this.preferred(provider, catalog).await,
                Err(error) => Err(error),
            };
            this.finish_login(&app, provider, &cancel, result);
        });
    } else {
        this.begin_provider(provider)?; this.emit(&app);
        tauri::async_runtime::spawn(async move {
            if this.closing.load(Ordering::Acquire) || this.close_requested.load(Ordering::Acquire) { return; }
            #[cfg(windows)]
            let executable = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
                .map(|root| root.join("Programs/antigravity/Antigravity.exe"));
            #[cfg(windows)]
            let opened = match executable.filter(|path| path.is_file()) {
                Some(path) => app.opener().open_path(path.to_string_lossy().into_owned(), None::<&str>)
                    .map_err(|_| "Не удалось открыть Antigravity. Запусти официальный клиент и выполни вход.".to_owned()),
                None => Err("Установи Antigravity, войди в аккаунт и нажми «Проверить вход».".into()),
            };
            #[cfg(target_os = "linux")]
            let opened: Result<(), String> = match tokio::process::Command::new("gtk-launch").arg("antigravity").status().await {
                Ok(status) if status.success() => Ok(()),
                _ => Err("Открой Antigravity, войди в аккаунт и нажми «Проверить вход».".into()),
            };
            let mut view = this.view.lock().unwrap(); let state = Backend::provider_ui(&mut view, provider);
            state.loading = false; state.auth_pending = opened.is_ok();
            match opened {
                Ok(()) => state.status = "Войди в Antigravity, затем нажми «Проверить вход»".into(),
                Err(error) => { state.status = error.clone(); view.error = Some(error); }
            }
            drop(view); this.emit(&app);
        });
    }
    Ok(())
}

#[tauri::command]
async fn confirm_claude_subscription(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.begin_provider(ProviderId::Claude)?; backend.emit(&app);
    let _turn = backend.turns.hold(ProviderId::Claude).await;
    let result = backend.clients().confirm_claude_subscription().await;
    match result {
        Ok(catalog) => match backend.preferred(ProviderId::Claude, catalog).await {
            Ok(catalog) => { backend.apply_catalog(ProviderId::Claude, catalog); backend.emit(&app); Ok(()) }
            Err(error) => { backend.provider_failed(&app, ProviderId::Claude, error.clone()); Err(error) }
        },
        Err(error) => { backend.provider_failed(&app, ProviderId::Claude, error.clone()); Err(error) }
    }
}

#[tauri::command]
fn open_provider_usage(provider: ProviderId, app: tauri::AppHandle) -> Result<(), String> {
    let url = match provider {
        ProviderId::Chatgpt => "https://chatgpt.com/settings/usage",
        ProviderId::Claude => "https://claude.ai/settings/usage",
        ProviderId::Antigravity => return Err("Лимиты Antigravity доступны в официальном клиенте".into()),
    };
    app.opener().open_url(url, None::<&str>).map_err(|_| "Не удалось открыть настройки подписки".into())
}

#[tauri::command]
async fn confirm_budget(percent: u8, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.begin_provider(ProviderId::Chatgpt)?; backend.emit(&app);
    let _turn = backend.turns.hold(ProviderId::Chatgpt).await;
    let result = backend.clients().confirm_budget(percent).await;
    match result {
        Ok(catalog) => match backend.preferred(ProviderId::Chatgpt, catalog).await {
            Ok(catalog) => { backend.apply_catalog(ProviderId::Chatgpt, catalog); backend.emit(&app); Ok(()) }
            Err(error) => { backend.provider_failed(&app, ProviderId::Chatgpt, error.clone()); Err(error) }
        },
        Err(error) => { backend.provider_failed(&app, ProviderId::Chatgpt, error.clone()); Err(error) }
    }
}

#[tauri::command]
async fn refresh_models(provider: ProviderId, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.begin_provider(provider)?; backend.emit(&app);
    let _turn = backend.turns.hold(provider).await;
    let result = backend.clients().refresh_models(provider).await;
    match result {
        Ok(catalog) => match backend.preferred(provider, catalog).await {
            Ok(catalog) => { backend.apply_catalog(provider, catalog); backend.emit(&app); Ok(()) }
            Err(error) => { backend.provider_failed(&app, provider, error.clone()); Err(error) }
        },
        Err(error) => { backend.provider_failed(&app, provider, error.clone()); Err(error) }
    }
}

#[tauri::command]
async fn select_model(provider: ProviderId, model_id: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.begin_provider(provider)?; backend.emit(&app);
    let _turn = backend.turns.hold(provider).await;
    let result = backend.clients().select_model(provider, &model_id).await;
    match result {
        Ok(catalog) => {
            backend.apply_catalog(provider, catalog);
            let write = backend.settings_lock.lock().unwrap();
            let mut view = backend.view.lock().unwrap();
            match provider { ProviderId::Chatgpt => view.settings.chatgpt_model = Some(model_id), ProviderId::Antigravity => view.settings.antigravity_model = Some(model_id), ProviderId::Claude => view.settings.claude_model = Some(model_id) }
            drop(view); let saved = backend.persist_unlocked(); drop(write); backend.emit(&app); saved
        }
        Err(error) => { backend.provider_failed(&app, provider, error.clone()); Err(error) }
    }
}

#[tauri::command]
async fn update_settings(mut settings: Settings, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    settings.validate()?;
    let old = {
        let mut view = backend.view.lock().unwrap();
        let recognition_change = view.settings.python_path != settings.python_path || view.settings.cuda_lib_path != settings.cuda_lib_path
            || view.settings.whisper_model != settings.whisper_model;
        let capture_change = view.settings.mic_enabled != settings.mic_enabled || view.settings.system_enabled != settings.system_enabled
            || view.settings.mic_device_id != settings.mic_device_id || view.settings.system_device_id != settings.system_device_id
            || recognition_change
            || view.settings.antigravity_path != settings.antigravity_path || view.settings.claude_path != settings.claude_path;
        if recognition_change && backend.audio_initializing.load(Ordering::Acquire) { return Err("Дождись завершения подготовки распознавания".into()); }
        let busy_cli_change = (view.settings.antigravity_path != settings.antigravity_path && (view.providers.antigravity.loading || view.providers.antigravity.auth_pending))
            || (view.settings.claude_path != settings.claude_path && (view.providers.claude.loading || view.providers.claude.auth_pending));
        if view.busy || (view.listening && capture_change) || busy_cli_change || backend.close_requested.load(Ordering::Acquire) || backend.closing.load(Ordering::Acquire) {
            return Err("Останови расшифровку перед сменой устройств и дождись завершения операций".into());
        }
        // Model choices are owned by their own commands, never by an older settings dialog snapshot.
        keep_model_choices(&mut settings, &view.settings);
        view.busy = true;
        view.settings.clone()
    };
    // The settings form does not carry this marker; without it the next start would forget the chosen devices.
    settings.device_choice_version = old.device_choice_version;
    backend.emit(&app);
    let changed_antigravity = old.antigravity_path != settings.antigravity_path;
    let changed_claude = old.claude_path != settings.claude_path;
    let new_antigravity_path = settings.antigravity_path.clone();
    let new_claude_path = settings.claude_path.clone();
    let changed_audio = old.python_path != settings.python_path || old.cuda_lib_path != settings.cuda_lib_path
        || old.whisper_model != settings.whisper_model
        || (!backend.view.lock().unwrap().audio_ready && !backend.audio_initializing.load(Ordering::Acquire));
    let result: Result<(), String> = async {
        {
            let _write = backend.settings_lock.lock().unwrap();
            { let mut view = backend.view.lock().unwrap();
              // These preferences have dedicated commands; an older dialog cannot overwrite them.
              keep_model_choices(&mut settings, &view.settings);
              settings.hide_from_capture = view.settings.hide_from_capture;
              settings.window_opacity = view.settings.window_opacity;
              view.settings = settings; }
            if let Err(error) = backend.persist_unlocked() {
                let mut view = backend.view.lock().unwrap();
                let current = std::mem::replace(&mut view.settings, old);
                keep_model_choices(&mut view.settings, &current);
                view.settings.hide_from_capture = current.hide_from_capture; view.settings.window_opacity = current.window_opacity;
                return Err(error);
            }
        }
        if changed_antigravity {
            let _turn = backend.turns.hold(ProviderId::Antigravity).await;
            backend.clients().configure_cli(ProviderId::Antigravity, PathBuf::from(new_antigravity_path)).await?;
            backend.view.lock().unwrap().providers.antigravity = ProviderState::default();
        }
        if changed_claude {
            let _turn = backend.turns.hold(ProviderId::Claude).await;
            backend.clients().configure_cli(ProviderId::Claude, PathBuf::from(new_claude_path)).await?;
            backend.view.lock().unwrap().providers.claude = ProviderState::default();
        }
        if changed_audio {
            { let mut view = backend.view.lock().unwrap(); view.audio_ready = false; view.audio_status = "Перезапуск Whisper…".into(); }
            backend.transcriber.lock().unwrap().take();
            backend.inner().prepare_audio(app.clone());
        }
        Ok(())
    }.await;
    backend.view.lock().unwrap().busy = false;
    backend.emit(&app);
    result?;
    if changed_antigravity { refresh_models(ProviderId::Antigravity, app.clone(), backend.clone()).await?; }
    if changed_claude { refresh_models(ProviderId::Claude, app, backend).await?; }
    Ok(())
}

#[tauri::command]
async fn update_window_appearance(hide_from_capture: bool, window_opacity: u8,
    app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    if !(30..=100).contains(&window_opacity) { return Err("Непрозрачность окна должна быть от 30 до 100%".into()); }
    let this = backend.inner().clone();
    let handle = app.clone();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let result = (|| -> Result<(), String> {
            if this.closing.load(Ordering::Acquire) || this.close_requested.load(Ordering::Acquire) { return Err("Окно закрывается".into()); }
            let window = handle.get_webview_window("main").ok_or("Окно приложения не найдено")?;
            let _write = this.settings_lock.lock().unwrap();
            let old = { let view = this.view.lock().unwrap(); (view.settings.hide_from_capture, view.settings.window_opacity) };
            if let Err(error) = window_appearance::apply(&window, hide_from_capture, window_opacity) {
                this.view.lock().unwrap().window_appearance_applied = false;
                return Err(error);
            }
            { let mut view = this.view.lock().unwrap();
              view.settings.hide_from_capture = hide_from_capture; view.settings.window_opacity = window_opacity;
              view.window_appearance_applied = true; }
            if let Err(error) = this.persist_unlocked() {
                let rollback = window_appearance::apply(&window, old.0, old.1);
                let mut view = this.view.lock().unwrap();
                view.settings.hide_from_capture = old.0; view.settings.window_opacity = old.1;
                view.window_appearance_applied = rollback.is_ok();
                return Err(match rollback { Ok(()) => error, Err(rollback_error) => format!("{error}. Не удалось вернуть оформление окна: {rollback_error}") });
            }
            Ok(())
        })();
        if let Err(error) = &result { this.view.lock().unwrap().error = Some(error.clone()); }
        this.emit(&handle);
        let _ = sender.send(result);
    }).map_err(|_| "Не удалось передать настройки окна Windows".to_string())?;
    receiver.await.map_err(|_| "Окно закрылось до завершения настройки".to_string())?
}

#[tauri::command]
fn open_usage_settings(app: tauri::AppHandle) -> Result<(), String> {
    app.opener().open_url("https://chatgpt.com/settings/usage", None::<&str>).map_err(|_| "Не удалось открыть настройки ChatGPT".into())
}

fn workspace_path() -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap().to_path_buf() }

fn show_main_window(app: &tauri::AppHandle) -> Result<(), String> {
    let window = app.get_webview_window("main").ok_or("Окно приложения не найдено")?;
    window.unminimize().map_err(|_| "Не удалось развернуть окно")?;
    window.show().map_err(|_| "Не удалось показать окно")?;
    window.set_focus().map_err(|_| "Не удалось активировать окно")?;
    #[cfg(windows)]
    window.set_skip_taskbar(true).map_err(|_| "Не удалось скрыть значок панели задач")?;
    Ok(())
}

fn install_hotkeys(app: &tauri::AppHandle, backend: &Arc<Backend>) {
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var("GDK_BACKEND").as_deref() != Ok("x11") {
        backend.view.lock().unwrap().hotkey_error = Some("В Wayland открой настройки или создай комнату кнопкой в окне. Глобальные сочетания доступны в X11.".into());
        return;
    }
    let listener = backend.clone();
    let plugin = tauri_plugin_global_shortcut::Builder::new().with_handler(move |app, shortcut, event| {
        let Some(action) = hotkeys::action(shortcut, event.state()) else { return; };
        if listener.closing.load(Ordering::Acquire) || listener.close_requested.load(Ordering::Acquire) { return; }
        match action {
            hotkeys::HotkeyAction::Screenshot => {
                // The picture is taken before the window comes forward, so it shows what the user sees.
                let this = listener.clone(); let handle = app.clone();
                tauri::async_runtime::spawn_blocking(move || this.take_screenshot(&handle));
            }
            hotkeys::HotkeyAction::Menu => {
                if let Err(error) = show_main_window(app) { listener.fail(app, error); return; }
                let mut view = listener.view.lock().unwrap();
                if listener.closing.load(Ordering::Acquire) || listener.close_requested.load(Ordering::Acquire) { return; }
                view.menu_request_id = listener.menu_requests.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
                drop(view); listener.emit(app);
            }
            hotkeys::HotkeyAction::NewRoom => {
                if let Err(error) = show_main_window(app) { listener.fail(app, error); return; }
                let this = listener.clone(); let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(error) = switch_room(handle.clone(), this.clone(), RoomTarget::New).await { this.fail(&handle, error); }
                });
            }
        }
    }).build();
    if let Err(error) = app.plugin(plugin) {
        backend.view.lock().unwrap().hotkey_error = Some(format!("Горячие клавиши недоступны: {error}"));
        return;
    }
    let mut failures = Vec::new();
    for (shortcut, _, label) in hotkeys::bindings() {
        if let Err(error) = app.global_shortcut().register(shortcut) {
            failures.push(format!("{label}: не удалось зарегистрировать сочетание, возможно, оно занято другим приложением. {error}"));
        }
    }
    backend.view.lock().unwrap().hotkey_error = if failures.is_empty() { None } else { Some(failures.join("\n")) };
}

fn save_before_close(session: &mut RoomSession, closing: &AtomicBool) -> Result<(), String> {
    session.save()?;
    closing.store(true, Ordering::Release);
    Ok(())
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .on_window_event(|window, event| {
            if window.label() != "main" { return; }
            let tauri::WindowEvent::CloseRequested { api, .. } = event else { return; };
            let backend = window.state::<Arc<Backend>>();
            let drain_capture = {
                let mut view = backend.view.lock().unwrap();
                backend.close_requested.store(true, Ordering::Release);
                if view.listening {
                    api.prevent_close();
                    view.audio_status = "Сохраняю последнюю фразу перед закрытием…".into(); true
                } else { false }
            };
            if drain_capture {
                backend.stop_capture();
                backend.emit(window.app_handle());
                return;
            }
            let result = {
                let mut session = backend.session.lock().unwrap();
                let result = save_before_close(&mut session, &backend.closing);
                backend.sync_saved_room(&session, result)
            };
            if let Err(error) = result {
                api.prevent_close();
                backend.close_requested.store(false, Ordering::Release);
                backend.fail(window.app_handle(), format!("{error}. Окно оставлено открытым, чтобы сохранить текст. Используй восстановление комнаты или экспорт Markdown."));
            }
        })
        .invoke_handler(tauri::generate_handler![get_state, dismiss_error, start_listening, stop_listening, refresh_devices,
            request_answer, summarize_room, cancel_answer, create_room, create_room_like, open_room, rename_room,
            pin_room, add_message, load_more_history, export_room, read_screenshot, search_rooms, recover_room, trash_room, restore_room,
            connect_chatgpt, connect_provider, cancel_provider_login, confirm_budget, confirm_claude_subscription, open_provider_usage,
            refresh_models, select_model, update_settings, update_window_appearance, open_usage_settings,
            set_room_language, set_room_translation, set_room_prep, continue_translation, translate_missed, select_translation_model])
        .setup(|app| {
            let workspace = workspace_path();
            let config_dir = app.path().app_config_dir()?;
            fs::create_dir_all(&config_dir)?;
            let settings_file = config_dir.join("settings.json");
            let mut settings = fs::read(&settings_file).ok().and_then(|bytes| Settings::load(&bytes))
                .unwrap_or_else(|| Settings::defaults(&workspace));
            let resource_dir = app.path().resource_dir()?;
            #[cfg(windows)]
            let bundled_agy = resource_dir.join("vendor/agy.exe");
            #[cfg(windows)]
            if (!settings_file.exists() || !Path::new(&settings.antigravity_path).is_file()) && bundled_agy.is_file() {
                settings.antigravity_path = bundled_agy.to_string_lossy().into();
            }
            #[cfg(windows)]
            if !settings_file.exists() {
                if let Ok(bytes) = fs::read(workspace.join("identityproxy-prototype/runtime/state.json")) {
                    if let Ok(old) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                        if let Some(model) = old["selected_model"].as_str() {
                            if old["selected_provider"].as_str() == Some("Antigravity") {
                                settings.provider = "antigravity".into(); settings.antigravity_model = Some(model.into());
                            } else if old["selected_provider"].as_str() == Some("ChatGPT") { settings.chatgpt_model = Some(model.into()); }
                        }
                    }
                }
            }
            let registration_dir = config_dir.join("chatgpt");
            fs::create_dir_all(&registration_dir)?;
            #[cfg(windows)]
            for (file, key) in [("registration.json", "client_id"), ("host-id.json", "ext_agent_host_id")] {
                let destination = registration_dir.join(file);
                if !destination.exists() {
                    let source = workspace.join("identityproxy-feasibility-check/chatgpt").join(file);
                    if let Ok(bytes) = fs::read(source) {
                        if let Ok(record) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                            if let Some(id) = record.get(key).and_then(|v| v.as_str()) {
                                // Only public registration identifiers migrate; OAuth credentials never do.
                                fs::write(destination, serde_json::to_vec(&serde_json::json!({key: id}))?)?;
                            }
                        }
                    }
                }
            }
            let work_dir = config_dir.join("antigravity-work");
            let bundled_worker = resource_dir.join("resources/whisper_worker.py");
            let worker_path = if bundled_worker.is_file() { bundled_worker } else { Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/whisper_worker.py") };
            let clients = Arc::new(Providers::new(registration_dir, PathBuf::from(&settings.antigravity_path), work_dir, PathBuf::from(&settings.claude_path))?);
            let room_store = rooms::RoomStore::open(config_dir.join("rooms"))?;
            let mut initial_view = AppState::new(settings);
            match room_store.list_available() { Ok((rooms, recoveries)) => { initial_view.rooms = rooms; initial_view.room_recoveries = recoveries; }, Err(error) => initial_view.error = Some(error) }
            match room_store.trash_list() { Ok(rooms) => initial_view.trash_rooms = rooms, Err(error) => initial_view.error = Some(error) }
            let session = Arc::new(Mutex::new(RoomSession::new(room_store)));
            let backend = Arc::new(Backend {
                view: Mutex::new(initial_view), emit_lock: Mutex::new(()), session: session.clone(), turns: Turns::new(session),
                providers: clients, transcriber: Mutex::new(None), capture_stop: Mutex::new(None),
                capture_cancel: Mutex::new(None), answer_cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
                login_cancel: Mutex::new(HashMap::new()),
                closing: Arc::new(AtomicBool::new(false)), close_requested: AtomicBool::new(false), menu_requests: AtomicU64::new(0), audio_generation: AtomicU64::new(0),
                audio_initializing: AtomicBool::new(false), audio_init_threads: Mutex::new(Vec::new()),
                settings_file, settings_lock: Mutex::new(()), worker_path, screenshot_busy: AtomicBool::new(false),
            });
            app.manage(backend.clone());
            let window = app.get_webview_window("main").ok_or("Окно приложения не создано")?;
            #[cfg(windows)]
            {
                let appearance = { let view = backend.view.lock().unwrap(); (view.settings.hide_from_capture, view.settings.window_opacity) };
                window_appearance::apply(&window, appearance.0, appearance.1)?;
                window.set_skip_taskbar(true)?;
                backend.view.lock().unwrap().window_appearance_applied = true;
            }
            window.show()?;
            install_hotkeys(app.handle(), &backend);
            backend.prepare_audio(app.handle().clone());
            spawn_translation(backend.clone(), app.handle().clone());
            #[cfg(windows)]
            {
                // Headphones connected later appear in the settings without a restart.
                let (watching, handle) = (backend.clone(), app.handle().clone());
                let watcher = audio::watch_devices(backend.closing.clone(), move |devices| {
                    watching.view.lock().unwrap().devices = devices.into();
                    watching.emit(&handle);
                });
                backend.audio_init_threads.lock().unwrap().push(watcher);
            }
            for provider in [ProviderId::Antigravity, ProviderId::Claude] {
                let bootstrap = backend.clone(); let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    if bootstrap.begin_provider(provider).is_err() { return; }
                    bootstrap.emit(&handle);
                    let _turn = bootstrap.turns.hold(provider).await;
                    let result = match bootstrap.clients().refresh_models(provider).await {
                        Ok(catalog) => bootstrap.preferred(provider, catalog).await,
                        Err(error) => Err(error),
                    };
                    match result {
                        Ok(catalog) => bootstrap.apply_catalog(provider, catalog),
                        Err(error) => { let mut view = bootstrap.view.lock().unwrap();
                            let state = Backend::provider_ui(&mut view, provider); state.loading = false; state.connected = false; state.status = error; }
                    }
                    bootstrap.emit(&handle);
                });
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Не удалось запустить While We Talk");
    app.run(|app, event| {
        if let tauri::RunEvent::Exit = event {
            if let Some(shortcuts) = app.try_state::<tauri_plugin_global_shortcut::GlobalShortcut<tauri::Wry>>() { let _ = shortcuts.unregister_all(); }
            app.state::<Arc<Backend>>().shutdown();
        }
    });
}

#[cfg(test)]
mod close_tests {
    use super::*;
    #[test]
    fn cancelling_login_does_not_unlock_a_running_provider_operation() {
        let mut state = ProviderState { loading: true, auth_pending: true, status: "Проверяю подключение…".into(), ..Default::default() };
        cancel_login_wait(&mut state, None);
        assert!(state.loading);
        assert!(!state.auth_pending);
        assert_eq!(state.status, "Проверяю подключение…");
        let cancel = AtomicBool::new(false);
        state.auth_pending = true;
        cancel_login_wait(&mut state, Some(&cancel));
        assert!(cancel.load(Ordering::Acquire));
        assert!(state.loading && state.auth_pending);
        state.loading = false;
        cancel_login_wait(&mut state, None);
        assert_eq!(state.status, "Вход отменён");
    }
    #[test]
    fn a_refused_translation_shows_on_the_card_unless_a_login_owns_it() {
        let ready = || ProviderState { connected: true, budget_confirmed: true, selected_model: Some("claude-example".into()),
            models: vec![UiModel { id: "claude-example".into(), name: "Claude".into(), context_window: None }],
            status: "Моделей: 1 · готово".into(), ..Default::default() };
        // The service turned the login down: the card says so, as after a refused answer.
        let logged_out = Catalog { connected: false, ..Default::default() };
        let mut card = ready();
        show_translation_refusal(&mut card, ProviderId::Claude, logged_out.clone());
        assert_eq!((card.connected, card.status.as_str()), (false, "Нужно войти"));
        // A login or a check of the connection owns the card: the refusal leaves it alone.
        for (loading, auth_pending) in [(true, false), (false, true)] {
            let mut card = ProviderState { loading, auth_pending, status: "Проверяю подключение…".into(), ..ready() };
            show_translation_refusal(&mut card, ProviderId::Claude, logged_out.clone());
            assert_eq!((card.loading, card.auth_pending, card.connected, card.status.as_str()), (loading, auth_pending, true, "Проверяю подключение…"));
        }
    }
    #[test]
    fn closing_waits_for_a_successful_save_and_retry_preserves_ready_text() {
        let directory = std::env::temp_dir().join(format!("sobesednik-close-{:032x}", rand::random::<u128>()));
        let mut session = RoomSession::new(rooms::RoomStore::open(directory.clone()).unwrap());
        session.create().unwrap();
        session.add_utterance("user", "Уже сохранённая реплика", Instant::now()).unwrap();
        let id = session.room.as_ref().unwrap().id.clone();
        let path = directory.join(format!("{id}.json"));
        let original = fs::read(&path).unwrap();
        fs::write(&path, b"broken test file").unwrap();
        assert!(session.add_utterance("user", "Готовый текст после ошибки записи", Instant::now()).is_err());
        let closing = AtomicBool::new(false);
        assert!(save_before_close(&mut session, &closing).is_err());
        assert!(!closing.load(Ordering::Acquire));
        assert_eq!(session.conversation.entries().len(), 2);
        fs::write(&path, original).unwrap();
        save_before_close(&mut session, &closing).unwrap();
        assert!(closing.load(Ordering::Acquire));
        drop(session);
        let recovered = rooms::RoomStore::open(directory.clone()).unwrap().load(&id).unwrap();
        assert_eq!(recovered.entries[1].text, "Готовый текст после ошибки записи");
        for entry in fs::read_dir(&directory).unwrap() { fs::remove_file(entry.unwrap().path()).unwrap(); }
        fs::remove_dir(directory).unwrap();
    }
}

#[cfg(test)]
mod turn_tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn an_answer_takes_the_service_from_translation_and_gives_it_back() {
        let directory = std::env::temp_dir().join(format!("sobesednik-turns-{:032x}", rand::random::<u128>()));
        let mut room = RoomSession::new(rooms::RoomStore::open(directory.clone()).unwrap());
        room.create().unwrap();
        let room_id = room.room.as_ref().unwrap().id.clone();
        room.set_translate(&room_id, true).unwrap();
        room.add_speech("microphone", "Расскажи про Омск", "ru", Instant::now()).unwrap();
        let phrase = room.conversation.entries()[0].id.clone();
        let session = Arc::new(Mutex::new(room));
        let turns = Turns::new(session.clone());

        let gate = turns.try_translation(ProviderId::Claude).expect("сервис свободен");
        let batch = session.lock().unwrap().next_translation(ProviderId::Claude).expect("фраза ждёт перевода");
        assert_eq!(batch.ids, [phrase.clone()]);
        let holding = tokio::spawn({ let turns = turns.clone(); async move { turns.hold(ProviderId::Claude).await } });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!holding.is_finished(), "ответ ждёт, пока перевод отдаст сервис");
        assert!(batch.cancel.load(Ordering::Acquire), "идущий перевод отменён");

        // As in the loop: the service goes back first, then the cancelled request is recorded.
        drop(gate);
        session.lock().unwrap().finish_translation(&batch, Outcome::Failed("Запрос отменён".into())).unwrap();
        let hold = tokio::time::timeout(Duration::from_secs(1), holding).await.expect("ответ получил сервис").unwrap();
        assert!(turns.try_translation(ProviderId::Claude).is_none(), "пока идёт ответ, перевод не берёт сервис");
        assert!(session.lock().unwrap().next_translation(ProviderId::Claude).is_none());

        drop(hold);
        tokio::time::timeout(Duration::from_secs(1), turns.wake.notified()).await.expect("конец ответа будит перевод");
        let _gate = turns.try_translation(ProviderId::Claude).expect("сервис снова свободен");
        let again = session.lock().unwrap().next_translation(ProviderId::Claude).expect("фраза снова в очереди");
        assert_eq!(again.ids, [phrase]);
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn a_batch_cancelled_for_an_answer_that_ended_first_goes_again() {
        let directory = std::env::temp_dir().join(format!("sobesednik-turns-{:032x}", rand::random::<u128>()));
        let mut room = RoomSession::new(rooms::RoomStore::open(directory.clone()).unwrap());
        room.create().unwrap();
        let room_id = room.room.as_ref().unwrap().id.clone();
        room.set_translate(&room_id, true).unwrap();
        room.add_speech("system", "Tell me about Omsk", "en", Instant::now()).unwrap();
        let phrase = room.conversation.entries()[0].id.clone();
        let session = Arc::new(Mutex::new(room));
        let turns = Turns::new(session.clone());

        let gate = turns.try_translation(ProviderId::Claude).expect("сервис свободен");
        let batch = session.lock().unwrap().next_translation(ProviderId::Claude).expect("фраза ждёт перевода");
        let holding = tokio::spawn({ let turns = turns.clone(); async move { turns.hold(ProviderId::Claude).await } });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(batch.cancel.load(Ordering::Acquire), "идущий перевод отменён");
        drop(gate);
        // A short answer (cancelled by the person, or a model choice) ends before the loop
        // gets the session to record its cancelled request.
        let hold = tokio::time::timeout(Duration::from_secs(1), holding).await.expect("ответ получил сервис").unwrap();
        drop(hold);
        session.lock().unwrap().finish_translation(&batch, Outcome::Failed("Запрос отменён".into())).unwrap();

        assert_eq!(session.lock().unwrap().translation_view().stopped, None, "отмена ради ответа не останавливает перевод");
        let _gate = turns.try_translation(ProviderId::Claude).expect("сервис снова свободен");
        let again = session.lock().unwrap().next_translation(ProviderId::Claude).expect("фраза снова в очереди");
        assert_eq!(again.ids, [phrase]);
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn model_choices_never_come_from_the_settings_form() {
        let mut current = Settings::defaults(Path::new("C:/test"));
        current.chatgpt_model = Some("gpt-answers".into());
        current.antigravity_model = Some("agy-answers".into());
        current.claude_model = Some("claude-answers".into());
        current.chatgpt_translation_model = Some("gpt-translation".into());
        current.claude_translation_model = Some("claude-translation".into());
        let mut form = Settings::defaults(Path::new("C:/test"));
        form.chatgpt_model = Some("stale".into());
        form.antigravity_model = Some("stale".into());
        form.antigravity_translation_model = Some("stale".into());
        form.claude_translation_model = Some("stale".into());
        form.whisper_hint = "Омск".into();
        keep_model_choices(&mut form, &current);
        assert_eq!([form.chatgpt_model.as_deref(), form.antigravity_model.as_deref(), form.claude_model.as_deref()],
            [Some("gpt-answers"), Some("agy-answers"), Some("claude-answers")]);
        assert_eq!([form.chatgpt_translation_model.as_deref(), form.antigravity_translation_model.as_deref(), form.claude_translation_model.as_deref()],
            [Some("gpt-translation"), None, Some("claude-translation")]);
        assert_eq!(form.whisper_hint, "Омск");
    }

    #[test]
    fn the_translation_model_follows_the_service() {
        let mut settings = Settings::defaults(Path::new("C:/test"));
        settings.chatgpt_translation_model = Some("gpt-mini".into());
        settings.claude_translation_model = Some("claude-haiku".into());
        assert_eq!(translation_model(&settings, ProviderId::Chatgpt).as_deref(), Some("gpt-mini"));
        assert_eq!(translation_model(&settings, ProviderId::Claude).as_deref(), Some("claude-haiku"));
        assert_eq!(translation_model(&settings, ProviderId::Antigravity), None);
    }
}

#[cfg(test)]
mod screenshot_request_tests {
    use super::*;
    use base64::Engine;
    #[test]
    fn an_answer_shows_the_latest_unseen_screenshots_only_to_a_service_that_sees_pictures() {
        let directory = std::env::temp_dir().join(format!("sobesednik-shots-{:032x}", rand::random::<u128>()));
        let mut session = RoomSession::new(rooms::RoomStore::open(directory.clone()).unwrap());
        session.create().unwrap();
        session.add_utterance("user", "Что на экране?", Instant::now()).unwrap();
        for picture in ["one", "two", "three", "four"] { session.add_screenshot(picture.as_bytes()).unwrap(); }
        let room = session.room.clone().unwrap();
        let encoded = |picture: &str| base64::engine::general_purpose::STANDARD.encode(picture);
        let (images, note, seen) = screenshots_for(&session.store, &room, ProviderId::Claude);
        assert_eq!(images, ["two", "three", "four"].map(encoded));
        assert!(note.contains("index: 2, 3, 4,") && note.contains("Остальные снимки (1) не приложены."), "{note}");
        assert!(seen);
        // A service without pictures leaves them for the next answer from one that sees them.
        let (images, note, seen) = screenshots_for(&session.store, &room, ProviderId::Antigravity);
        assert!(images.is_empty() && note.contains("не принимает изображения") && !seen, "{note}");
        // A lost picture stays behind, and the others still go.
        fs::remove_file(directory.join("screenshots").join(&room.id).join(room.entries[3].image.as_deref().unwrap())).unwrap();
        let (images, note, _) = screenshots_for(&session.store, &room, ProviderId::Chatgpt);
        assert_eq!(images, ["two", "four"].map(encoded));
        assert!(note.contains("index: 2, 4,") && note.contains("Остальные снимки (2) не приложены."), "{note}");
        drop(session); fs::remove_dir_all(directory).unwrap();
    }
}
