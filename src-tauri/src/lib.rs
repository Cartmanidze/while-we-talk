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
mod blocks;
mod compaction;
mod early;
mod journal;
mod listening;

use crate::core::*;
use providers::{Catalog, ProviderEvent, ProviderId, Providers};
use std::{collections::HashMap, fs, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering}}, time::{Duration, Instant}};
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
    transcriber: Mutex<Option<Arc<Transcriber>>>,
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
        view.compaction = session.compaction_view();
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
        view.clear_error_for_request();
        Ok(())
    }
    fn apply_catalog(&self, provider: ProviderId, catalog: Catalog) {
        show_catalog(Self::provider_ui(&mut self.view.lock().unwrap(), provider), provider, catalog);
    }
    /// A translation or a background compression was refused: the card of its service shows what the refusal changed
    /// in the connection. The catalog waits for the client: an answer of Claude holds it for the whole request.
    async fn background_refused(&self, provider: ProviderId) {
        let Ok(catalog) = self.clients().settled_catalog(provider).await else { return };
        show_background_refusal(Self::provider_ui(&mut self.view.lock().unwrap(), provider), provider, catalog);
    }
    /// The windows Claude Code reported go to the card of Claude. The caller shows the card with its own `emit`.
    async fn learn_windows(&self, provider: ProviderId) {
        if provider != ProviderId::Claude { return; }
        let Ok(catalog) = self.clients().settled_catalog(provider).await else { return };
        take_windows(Self::provider_ui(&mut self.view.lock().unwrap(), provider), &catalog);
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
            let prepared = (|| -> Result<(Transcriber, transcription::WarmupResult), String> {
                let devices = audio::enumerate_devices()?;
                // The saved choice stays empty while the user has not picked a device: an
                // empty choice follows the system, a stored one would freeze it.
                this.view.lock().unwrap().devices = devices.into();
                this.emit(&app);
                this.launch_whisper()
            })();
            match &prepared {
                Ok((engine, warmup)) => journal::write(journal::Part::Whisper, "готов", &[
                    ("модель", warmup.model.clone()),
                    ("устройство", if engine.on_graphics_card() { "видеокарта" } else { "процессор" }.to_string()),
                    ("загрузка", format!("{:.2}с", warmup.load_seconds)),
                    ("прогрев", format!("{:.2}с", warmup.warmup_seconds)),
                ]),
                Err(error) => journal::write(journal::Part::Whisper, "не запустился", &[("причина", error.clone())]),
            }
            if generation != this.audio_generation.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire) {
                this.audio_initializing.store(false, Ordering::Release); return;
            }
            match prepared {
                Ok((engine, warmup)) => {
                    let notice = engine.notice().map(str::to_owned);
                    *this.transcriber.lock().unwrap() = Some(Arc::new(engine));
                    this.view.lock().unwrap().recognition_ready(&warmup.model, notice);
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
    /// The window is closing or the app is quitting.
    fn closes(&self) -> bool { self.closing.load(Ordering::Acquire) || self.close_requested.load(Ordering::Acquire) }
    /// Starts Whisper with the current settings, as `prepare_audio` did: the worker and what its warm-up said.
    fn launch_whisper(&self) -> Result<(Transcriber, transcription::WarmupResult), String> {
        let settings = self.view.lock().unwrap().settings.clone();
        let mut engine = Transcriber::new(Path::new(&settings.python_path), &self.worker_path, Path::new(&settings.cuda_lib_path), &settings.whisper_model)?;
        let warmup = engine.warmup()?;
        Ok((engine, warmup))
    }
    /// Changes what troubles listening, puts the notice into the view and sends the view if the notice changed.
    /// Nothing troubles a listening that has ended: a change that comes after its end is dropped.
    fn change_issues(&self, app: &tauri::AppHandle, change: impl FnOnce(&mut listening::Issues)) {
        let changed = {
            let mut view = self.view.lock().unwrap();
            if !view.listening { return; }
            change(&mut view.listening_issues);
            let notice = view.listening_issues.notice();
            let changed = notice != view.listening_notice;
            view.listening_notice = notice;
            changed
        };
        if changed { self.emit(app); }
    }
    /// The phrases waiting for Whisper into the notice: reads the queue under the view lock. Writes the start and the end of a lag.
    fn track_waiting(&self, app: &tauri::AppHandle, queue: &early::WorkQueue) {
        let mut lag = None;
        // The listening thread and the recogniser both count: under the view lock the later count is the one that stays.
        self.change_issues(app, |issues| {
            let waiting = queue.waiting();
            lag = issues.waiting(waiting.phrases).map(|started| (started, waiting));
        });
        match lag {
            Some((true, waiting)) => journal::write(journal::Part::Listening, "отставание",
                &[("ждут", waiting.phrases.to_string()), ("звук", journal::sound(waiting.sound))]),
            Some((false, _)) => journal::write(journal::Part::Listening, "отставание прошло", &[]),
            None => {}
        }
    }
    /// A warning of listening: the red bar, `[слушание] предупреждение текст=…`, emit.
    fn warn_listening(&self, app: &tauri::AppHandle, message: String) {
        journal::write(journal::Part::Listening, "предупреждение", &[("текст", message.clone())]);
        self.view.lock().unwrap().warn_listening(message);
        self.emit(app);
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

/// The worker of `Backend` for `listening::Decoder`.
struct LiveWhisper { this: Arc<Backend>, app: tauri::AppHandle }

/// Why Whisper does not start while the window closes.
const CLOSING_APP: &str = "Приложение закрывается";

impl listening::Whisper for LiveWhisper {
    fn transcribe(&mut self, source: audio::AudioSource, samples: &[f32], playback: &[f32], hint: &str,
                  language: SpeechLanguage) -> Result<transcription::Transcription, String> {
        let engine = self.this.transcriber.lock().unwrap().clone().ok_or_else(|| "Распознавание закрыто".to_string())?;
        engine.transcribe_channel(source == audio::AudioSource::Microphone, samples, playback, hint, language)
    }
    fn recovered(&self) -> bool {
        self.this.transcriber.lock().unwrap().as_ref().is_some_and(|engine| engine.healthy())
    }
    fn on_graphics_card(&self) -> bool {
        self.this.transcriber.lock().unwrap().as_ref().is_some_and(|engine| engine.on_graphics_card())
    }
    /// `audio_ready` stays true and `audio_initializing` untouched: otherwise `update_settings` would start a second Whisper.
    fn restart(&mut self) -> Result<(), String> {
        let this = &self.this;
        if this.closes() { return Err(CLOSING_APP.into()); }
        this.change_issues(&self.app, |issues| issues.whisper = true);
        // Closing a worker waits for its process to end: it leaves the lock first.
        let broken = this.transcriber.lock().unwrap().take();
        drop(broken);
        let (engine, warmup) = this.launch_whisper()?;
        let device = if engine.on_graphics_card() { "видеокарта" } else { "процессор" };
        let mut worker = this.transcriber.lock().unwrap();
        // `shutdown` takes the worker under this lock after it sets `closing`: a worker put here later would outlive the app.
        if this.closes() {
            drop(worker);
            drop(engine);
            return Err(CLOSING_APP.into());
        }
        *worker = Some(Arc::new(engine));
        drop(worker);
        this.change_issues(&self.app, |issues| issues.whisper = false);
        journal::write(journal::Part::Whisper, "перезапущен", &[("модель", warmup.model), ("устройство", device.to_owned()),
            ("загрузка", format!("{:.2}с", warmup.load_seconds))]);
        Ok(())
    }
    /// The button does not cut the pause short: the queue is still to be decoded.
    fn wait(&mut self, pause: Duration) -> bool {
        let this = &self.this;
        pause_unless(pause, || this.closes())
    }
}

/// Sleeps `pause` in steps of 100 ms. False at once when `stop` says so.
fn pause_unless(pause: Duration, stop: impl Fn() -> bool) -> bool {
    let until = Instant::now() + pause;
    loop {
        if stop() { return false; }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() { return true; }
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
}

/// The card of a service as its connection is now.
fn show_catalog(state: &mut ProviderState, provider: ProviderId, catalog: Catalog) {
    state.models = catalog.models.into_iter().map(|m| UiModel { id: m.id, name: m.name, context_window: m.context_window }).collect();
    state.selected_model = catalog.selected;
    state.connected = catalog.connected;
    state.budget_confirmed = catalog.budget_confirmed;
    state.extra_usage = catalog.extra_usage;
    state.catalog_source = catalog.catalog_source;
    state.loading = false; state.auth_pending = false;
    state.status = if !state.connected { "Нужно войти".into() }
    else if state.extra_usage == providers::ExtraUsage::On { providers::EXTRA_USAGE_ON.into() }
    else if !state.budget_confirmed && provider != ProviderId::Antigravity { "Ты вошёл в аккаунт. Проверь лимиты подписки.".into() }
    else if !state.models.is_empty() {
        format!("Моделей: {} · {}", state.models.len(), if state.selected_model.is_some() { "готово" } else { "выбери модель" })
    } else if state.connected { "Подключение есть. Обнови список моделей.".into() }
    else { "Подключи сервис".into() };
}

/// A refused translation or background compression shows on the card as a refused answer does: an expired login
/// asks to sign in again, paid usage asks to check the limits. A login or a check of the connection that owns
/// the card now is left alone.
fn show_background_refusal(state: &mut ProviderState, provider: ProviderId, catalog: Catalog) {
    if !state.loading && !state.auth_pending { show_catalog(state, provider, catalog); }
}

/// The windows the service learned go to the models of the card with the same id. Nothing else on the card changes.
fn take_windows(state: &mut ProviderState, catalog: &Catalog) {
    for model in &mut state.models {
        if let Some(learned) = catalog.models.iter().find(|learned| learned.id == model.id) {
            model.context_window = learned.context_window;
        }
    }
}

/// The service as the journal names it.
fn service_name(provider: ProviderId) -> &'static str {
    match provider { ProviderId::Chatgpt => "chatgpt", ProviderId::Antigravity => "antigravity", ProviderId::Claude => "claude" }
}

fn provider_id(name: &str) -> Result<ProviderId, String> {
    match name { "chatgpt" => Ok(ProviderId::Chatgpt), "antigravity" => Ok(ProviderId::Antigravity), "claude" => Ok(ProviderId::Claude), _ => Err("Неизвестный сервис".into()) }
}

/// Whose turn it is to talk to a service. The gate is who talks to it now: an answer, a change of connection
/// or translation. The lane is the background compression of Claude or ChatGPT, one per service, which goes
/// beside the gate. A gate is always taken before a lane, and only background compression takes a lane
/// without a gate, so the waits never close in a circle.
#[derive(Clone)]
struct Turns {
    session: Arc<Mutex<RoomSession>>,
    gates: [Arc<tokio::sync::Mutex<()>>; 3],
    lanes: [Arc<tokio::sync::Mutex<()>>; 3],
    /// Wakes the loop of translation.
    translate: Arc<tokio::sync::Notify>,
    /// Wakes the loop of background compression.
    compact: Arc<tokio::sync::Notify>,
}

fn service_slot(provider: ProviderId) -> usize {
    match provider { ProviderId::Chatgpt => 0, ProviderId::Antigravity => 1, ProviderId::Claude => 2 }
}

impl Turns {
    fn new(session: Arc<Mutex<RoomSession>>) -> Self {
        Self { session, gates: std::array::from_fn(|_| Arc::new(tokio::sync::Mutex::new(()))),
            lanes: std::array::from_fn(|_| Arc::new(tokio::sync::Mutex::new(()))),
            translate: Arc::new(tokio::sync::Notify::new()), compact: Arc::new(tokio::sync::Notify::new()) }
    }
    fn gate(&self, provider: ProviderId) -> Arc<tokio::sync::Mutex<()>> { self.gates[service_slot(provider)].clone() }
    fn lane(&self, provider: ProviderId) -> Arc<tokio::sync::Mutex<()>> { self.lanes[service_slot(provider)].clone() }
    /// Wakes both loops: translation and background compression.
    fn wake(&self) {
        self.translate.notify_one();
        self.compact.notify_one();
    }
    /// A change of connection: pauses translation and background compression for `provider`, cancels their running
    /// requests (they go again later) and waits until the service is free of both.
    async fn hold(&self, provider: ProviderId) -> Hold {
        {
            let mut session = self.session.lock().unwrap();
            session.translator.pause(provider);
            // Without it the end of a compression would free the lane while this waits for the gate, and the loop would start another.
            session.compactor.pause(provider);
        }
        // Made before the waits: a wait that is dropped still lifts the pauses.
        let mut hold = Hold { turns: self.clone(), provider, compaction: true, gate: None, lane: None };
        hold.gate = Some(self.gate(provider).lock_owned().await);
        hold.lane = Some(self.lane(provider).lock_owned().await);
        hold
    }
    /// An answer or a summary: pauses translation for `provider` and waits for the gate. A background compression
    /// of Claude or ChatGPT goes on beside it; on Antigravity, which takes one request at a time, it is cancelled.
    async fn hold_for_answer(&self, provider: ProviderId) -> Hold {
        {
            let mut session = self.session.lock().unwrap();
            session.translator.pause(provider);
            if provider == ProviderId::Antigravity { session.compactor.cancel(provider); }
        }
        let mut hold = Hold { turns: self.clone(), provider, compaction: false, gate: None, lane: None };
        hold.gate = Some(self.gate(provider).lock_owned().await);
        hold
    }
    /// The service for one translation request, unless an answer or a change of connection holds it.
    fn try_translation(&self, provider: ProviderId) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        self.gate(provider).try_lock_owned().ok()
    }
    /// Translation of `provider` has nothing to send now and gives the service back. On Antigravity background
    /// compression waits while translation has work, so it may go now. Without this wake it would wait for the next
    /// phrase, which makes translation wait again, and in a translated room it would never go.
    fn translation_idle(&self, provider: ProviderId, gate: tokio::sync::OwnedMutexGuard<()>) {
        drop(gate);
        if provider == ProviderId::Antigravity { self.compact.notify_one(); }
    }
    /// The service for a background compression: the free lane of Claude or ChatGPT, the free gate of Antigravity.
    fn try_compaction(&self, provider: ProviderId) -> Option<Lane> {
        let way = if provider == ProviderId::Antigravity { self.gate(provider) } else { self.lane(provider) };
        Some(Lane { turns: self.clone(), guard: Some(way.try_lock_owned().ok()?), wake: true })
    }
    /// The next background compression of `provider` and the lane it goes on. None: the lane is taken or there is no job.
    fn background_job(&self, provider: ProviderId, budget: usize) -> Option<(Lane, compaction::Job)> {
        let lane = self.try_compaction(provider)?;
        let job = self.session.lock().unwrap().next_compaction(provider, budget);
        let Some(job) = job else {
            lane.idle();
            // On Antigravity the try held the service translation takes too: a phrase that came meanwhile found it
            // taken, and its translation waits for a wake. Only a translation that can send now is woken: waking one
            // that cannot would bring both loops back to each other without end.
            let ready = provider == ProviderId::Antigravity && self.session.lock().unwrap().translator.ready(provider);
            if ready { self.translate.notify_one(); }
            return None;
        };
        Some((lane, job))
    }
    /// «Получить ответ» compresses the history itself: no background compression begins meanwhile, and on Claude
    /// and ChatGPT it waits for the one on its way. On Antigravity nothing is waited for: the answer holds the gate,
    /// and `hold_for_answer` cancelled the background compression. `stop` ends the wait: the answer was cancelled.
    async fn await_compaction(&self, provider: ProviderId, stop: impl Fn() -> bool) -> Result<ButtonCompaction, String> {
        self.session.lock().unwrap().compactor.set_button(true);
        // Made before the wait: a wait that stops or is dropped still lifts the flag.
        let mut button = ButtonCompaction { turns: self.clone(), lane: None };
        if provider == ProviderId::Antigravity { return Ok(button); }
        let stopped = async { while !stop() { tokio::time::sleep(std::time::Duration::from_millis(25)).await; } };
        tokio::select! {
            lane = self.lane(provider).lock_owned() => {
                button.lane = Some(lane);
                Ok(button)
            }
            _ = stopped => Err("Запрос отменён".into()),
        }
    }
}

/// An answer or a change of connection owns `provider` while this lives. It is made before any lock
/// of the session, so it goes after it: going, it locks the session to lift the pauses.
struct Hold {
    turns: Turns,
    provider: ProviderId,
    /// A change of connection: it also paused background compression and holds the lane.
    compaction: bool,
    gate: Option<tokio::sync::OwnedMutexGuard<()>>,
    lane: Option<tokio::sync::OwnedMutexGuard<()>>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.lane.take();
        self.gate.take();
        let mut session = self.turns.session.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        session.translator.unpause(self.provider);
        if self.compaction { session.compactor.unpause(self.provider); }
        drop(session);
        self.turns.wake();
    }
}

/// A background compression owns the lane of Claude or ChatGPT, or the gate of Antigravity, while this lives.
/// Going, it wakes both loops; given back with `idle`, it wakes nobody.
struct Lane { turns: Turns, guard: Option<tokio::sync::OwnedMutexGuard<()>>, wake: bool }

impl Lane {
    /// Gives the lane back when no job began. Nothing changed that the loops wait for, and a wake would bring
    /// the compaction loop straight back to the same empty try, without end.
    fn idle(mut self) { self.wake = false; }
}

impl Drop for Lane {
    fn drop(&mut self) {
        self.guard.take();
        if self.wake { self.turns.wake(); }
    }
}

/// «Получить ответ» compresses the history itself while this lives: it holds the lane, and no background
/// compression begins. Going, it locks the session to lift the flag, so it never goes under that lock.
struct ButtonCompaction { turns: Turns, lane: Option<tokio::sync::OwnedMutexGuard<()>> }

impl Drop for ButtonCompaction {
    fn drop(&mut self) {
        self.lane.take();
        self.turns.session.lock().unwrap_or_else(std::sync::PoisonError::into_inner).compactor.set_button(false);
        self.turns.wake();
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
            this.turns.translate.notified().await;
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
                let Some(batch) = batch else { this.turns.translation_idle(provider, gate); break };
                let service = ("сервис", service_name(batch.provider).to_string());
                journal::write(journal::Part::Translation, "начат", &[service.clone()]);
                let started = Instant::now();
                let reply = this.clients().translate(batch.provider, model.as_deref(), translation::INSTRUCTIONS, &batch.prompt, batch.cancel.clone()).await;
                let took = ("длительность", journal::seconds(started.elapsed()));
                match &reply {
                    Ok(_) => journal::write(journal::Part::Translation, "завершён", &[took]),
                    Err(_) if batch.cancel.load(Ordering::Acquire) => journal::write(journal::Part::Translation, "отменён", &[service]),
                    Err(error) => journal::write(journal::Part::Translation, "не удался", &[took, ("ошибка", error.clone())]),
                }
                if reply.is_ok() { this.learn_windows(batch.provider).await; }
                drop(gate);
                if this.closing.load(Ordering::Acquire) { return; }
                // A request cancelled for an answer is no refusal: the card stays as it is.
                if reply.is_err() && !batch.cancel.load(Ordering::Acquire) { this.background_refused(batch.provider).await; }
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

/// The service for answers and the budget of its model, if a background compression may use it now. It asks of the
/// service what «Получить ответ» asks; an answer on its way, the room and listening are not its business:
/// the compression goes beside an answer, and `Compactor` knows about listening.
fn compaction_service(view: &AppState) -> Option<(ProviderId, usize)> {
    let provider = provider_id(&view.settings.provider).ok()?;
    let card = match provider {
        ProviderId::Chatgpt => &view.providers.chatgpt,
        ProviderId::Antigravity => &view.providers.antigravity,
        ProviderId::Claude => &view.providers.claude,
    };
    if card.loading || card.auth_pending { return None; }
    let model = card.selected_model.as_ref()?;
    if provider != ProviderId::Antigravity && (!card.connected || !card.budget_confirmed) { return None; }
    Some((provider, providers::input_budget(card.models.iter().find(|m| &m.id == model).and_then(|m| m.context_window))))
}

/// Compresses the beginning of a long conversation in the background while listening runs, so «Получить ответ»
/// finds a request that already fits: one job at a time, beside answers and translation on Claude and ChatGPT,
/// only while the service is free on Antigravity.
fn spawn_compaction(this: Arc<Backend>, app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            this.turns.compact.notified().await;
            while !this.closing.load(Ordering::Acquire) {
                let Some((provider, budget)) = compaction_service(&this.view.lock().unwrap()) else { break };
                let Some((lane, job)) = this.turns.background_job(provider, budget) else { break };
                // Only a job that began changes the footer.
                this.sync_room(&this.session.lock().unwrap());
                this.emit(&app);
                let service = ("сервис", service_name(job.provider).to_string());
                journal::write(journal::Part::Compression, "начато", &[service.clone()]);
                let started = Instant::now();
                let result = run_compaction(&this, &app, &job).await;
                let took = ("длительность", journal::seconds(started.elapsed()));
                match &result {
                    Ok(()) => journal::write(journal::Part::Compression, "завершено", &[took]),
                    Err(_) if job.cancel.load(Ordering::Acquire) => journal::write(journal::Part::Compression, "отменено", &[service]),
                    Err(error) => journal::write(journal::Part::Compression, "не удалось", &[took, ("ошибка", error.clone())]),
                }
                drop(lane);
                if this.closing.load(Ordering::Acquire) { return; }
                // A request cancelled for a room, a connection or an answer is no refusal: the card stays as it is.
                if result.is_err() && !job.cancel.load(Ordering::Acquire) { this.background_refused(job.provider).await; }
                let retry = {
                    let mut session = this.session.lock().unwrap();
                    let retry = session.finish_compaction(&job, result);
                    this.sync_room(&session);
                    retry
                };
                this.learn_windows(job.provider).await;
                this.emit(&app);
                if let Some(pause) = retry { tokio::time::sleep(pause).await; }
            }
        }
    });
}

/// Compresses `job` with the service it was made for and shows each saved part in the window.
async fn run_compaction(this: &Arc<Backend>, app: &tauri::AppHandle, job: &compaction::Job) -> Result<(), String> {
    compress_job(&this.session, job,
        |prompt, cancel| {
            let this = this.clone();
            async move { this.clients().compress(job.provider, &prompt, cancel).await }
        },
        |session, saved| this.sync_saved_room(session, saved),
        || this.emit(app),
        || this.closing.load(Ordering::Acquire),
    ).await
}

/// Compresses the entries of `job` part by part, one request each; each part becomes the memory of its room at once.
/// A part goes only while the job may go on (`RoomSession::compaction_may_go_on`). Otherwise the job ends cancelled
/// between parts: the parts done stay saved, and it goes on later. A part on its way is never interrupted:
/// an interrupted request spends the limit for nothing. `send` asks the service; `show` puts a saved part
/// into the window under the lock of the session, and `emit` sends the window out after it.
async fn compress_job<F: std::future::Future<Output = Result<String, String>>>(
    session: &Mutex<RoomSession>,
    job: &compaction::Job,
    send: impl Fn(String, Arc<AtomicBool>) -> F,
    show: impl Fn(&RoomSession, Result<(), String>) -> Result<(), String>,
    emit: impl Fn(),
    closing: impl Fn() -> bool,
) -> Result<(), String> {
    context::compress_with(job.entries.clone(), job.checkpoint.clone(), job.target, job.budget,
        |chunk| {
            let go_on = session.lock().unwrap().compaction_may_go_on(job);
            if !go_on { job.cancel.store(true, Ordering::Release); }
            let request = go_on.then(|| send(chunk.prompt, job.cancel.clone()));
            async move {
                match request {
                    Some(request) => request.await,
                    None => Err("Запрос отменён".to_string()),
                }
            }
        },
        |checkpoint| {
            let saved = {
                let mut session = session.lock().unwrap();
                let saved = session.save_compaction(job, checkpoint);
                show(&session, saved)
            };
            emit();
            saved
        },
        || job.cancel.load(Ordering::Acquire) || closing(),
    ).await.map(drop)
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
    this.turns.wake();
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
        if !view.audio_ready || view.listening || view.busy_beyond_answer() || this.close_requested.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire) { return Err("Дождись готовности распознавания и завершения текущего действия".into()); }
        if view.active_room_id.is_none() { return Err("Сначала создай или открой комнату".into()); }
        view.selected_devices()?;
        view.microphone_status = None; view.system_output_status = None;
        // An empty level means that the source has no device yet.
        view.levels = Levels { microphone: view.settings.mic_enabled.then_some(0.0), system: view.settings.system_enabled.then_some(0.0) };
        let cancel = Arc::new(AtomicBool::new(false));
        *this.capture_cancel.lock().unwrap() = Some(cancel.clone());
        view.listening = true; view.audio_status = "Включаю выбранные источники звука…".into(); view.error = None;
        view.listening_issues = listening::Issues::default(); view.listening_notice = None;
        cancel
    };
    {
        // Background compression spends the subscription only while listening runs.
        let mut session = this.session.lock().unwrap();
        session.compactor.set_listening(true);
        this.sync_room(&session);
    }
    this.emit(&app);
    this.turns.wake();
    std::thread::Builder::new().name("listening".into()).spawn(move || {
        let chosen = (|| -> Result<_, String> {
            // Systems without live device tracking read the current default as listening starts.
            #[cfg(not(windows))]
            if let Ok(devices) = audio::enumerate_devices() { this.view.lock().unwrap().devices = devices.into(); }
            let mut view = this.view.lock().unwrap();
            let selected = view.selected_devices()?;
            // An enabled source that got no device keeps an empty level for the whole session.
            view.levels = Levels { microphone: selected.0.as_ref().map(|_| 0.0), system: selected.1.as_ref().map(|_| 0.0) };
            Ok((selected, view.active_room_id.clone().unwrap_or_default()))
        })();
        let (error, end) = match chosen {
            Ok((selected, room)) => {
                journal::write(journal::Part::Listening, "начато", &[("комната", room),
                    ("микрофон", yes_no(selected.0.is_some())), ("звук_компьютера", yes_no(selected.1.is_some()))]);
                // Listening ends whatever happens in it: a closing window waits for its end. A panic in the captures, where
                // most of the work goes on, is caught inside `listen`, which still decodes the queue. This is the last guard, for the rest.
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listen(&this, &app, &cancel, selected)))
                    .unwrap_or_else(|_| (Some("Поток слушания неожиданно завершился".into()), DecoderEnd::default()))
            }
            Err(error) => (Some(error), DecoderEnd::default()),
        };
        end_listening(&this, &app, error, end);
    }).expect("failed to spawn thread");
    Ok(())
}

/// What the recogniser of one listening came to.
#[derive(Default)]
struct DecoderEnd {
    /// Whisper did not start again, or failed again and again: it is to be prepared anew.
    whisper_gave_up: bool,
    /// Why the last save of the room failed, while no save has worked since.
    unsaved: Option<String>,
}

/// Listening on the chosen microphone and computer sound: one capture after another until the
/// button, the window or a failure that does not pass ends it. Then the queue is decoded, and the room saved once more
/// if its last save failed. Returns why listening stopped, if not by the button or the window, and what the recogniser came to.
fn listen(this: &Arc<Backend>, app: &tauri::AppHandle, cancel: &AtomicBool,
    chosen: (Option<audio::Endpoint>, Option<audio::Endpoint>)) -> (Option<String>, DecoderEnd) {
    let queue = Arc::new(early::WorkQueue::default());
    // Closes the queue however this thread leaves: the recogniser must not wait forever.
    struct Closing(Arc<early::WorkQueue>);
    impl Drop for Closing { fn drop(&mut self) { self.0.close(); } }
    let _closing_queue = Closing(queue.clone());
    // Why the recogniser gave up, Whisper failing for good or the recogniser itself dying: it writes it, and listening stops.
    let failure = Arc::new(Mutex::new(None::<String>));
    let parallel = chosen.0.is_some() && chosen.1.is_some()
        && this.transcriber.lock().unwrap().as_ref().is_some_and(|engine| engine.parallel());
    journal::write(journal::Part::Whisper, "распознавание", &[("параллельно", yes_no(parallel))]);
    let decoder = spawn_decoder(this.clone(), app.clone(), queue.clone(), failure.clone(), parallel);
    // The button or the window, the app quitting, or a recogniser that gave up.
    let stopped = || cancel.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire) || failure.lock().unwrap().is_some();
    let sources: Vec<audio::AudioSource> = [(audio::AudioSource::Microphone, chosen.0.is_some()), (audio::AudioSource::System, chosen.1.is_some())]
        .into_iter().filter_map(|(source, on)| on.then_some(source)).collect();
    // Early copies pay off only on the graphics card. Nothing is decoded yet: the first answer may wait for the worker.
    let mut graphics_card = this.transcriber.lock().unwrap().as_ref().is_some_and(|engine| engine.on_graphics_card());
    let mut first = true;
    // A panic in the captures ends them like a failure that does not pass: the queue is still decoded, and the room saved.
    let captured = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listening::keep_capturing(&sources, &queue, &stopped,
        || {
            // A stop in the very moment a capture would start again: the devices stay closed.
            if stopped() { return Ok(()); }
            // The worker of the moment is asked at every start. While it decodes a phrase the last answer stands:
            // a capture never waits for Whisper, and the recogniser itself skips a copy that the worker cannot use.
            if let Ok(worker) = this.transcriber.try_lock() { graphics_card = worker.as_ref().is_some_and(|engine| engine.on_graphics_card()); }
            capture(this, app, cancel, &queue, &chosen, graphics_card, &mut first)
        },
        |reason| {
            journal::write(journal::Part::Sound, "сбой захвата", &[("причина", reason.to_owned())]);
            this.change_issues(app, |issues| issues.capture = true);
        },
        |pause| pause_unless(pause, &stopped))))
        .unwrap_or_else(|_| {
            // The capture of that moment is told to stop.
            this.stop_capture();
            Err("Поток слушания неожиданно завершился".into())
        });
    // No capture starts any more: what is left is the queue.
    this.change_issues(app, |issues| { issues.capture = false; issues.stopping = true; });
    queue.close();
    let decoded = wait_for_decoder(this, &queue, decoder);
    // The recogniser empties the queue unless it died: what still waits is lost.
    let lost = queue.drain();
    if lost.phrases > 0 {
        journal::write(journal::Part::Listening, "не расшифровано", &[("фраз", lost.phrases.to_string()), ("звук", journal::sound(lost.sound))]);
    }
    let (mut end, broken) = match decoded {
        Ok(end) => (end, None),
        Err(error) => (DecoderEnd::default(), Some(error)),
    };
    if let Some(reason) = end.unsaved.take() { end.unsaved = save_again(this, app, reason); }
    let error = captured.err().or_else(|| failure.lock().unwrap().take()).or(broken);
    (error, end)
}

/// One capture: starts it and hands its events on until it ends. Err: why this capture failed.
fn capture(this: &Backend, app: &tauri::AppHandle, cancel: &AtomicBool, queue: &early::WorkQueue,
    chosen: &(Option<audio::Endpoint>, Option<audio::Endpoint>), early_copies: bool, first: &mut bool) -> Result<(), String> {
    let mut session = audio::start_capture(chosen.0.clone(), chosen.1.clone(), early_copies)?;
    *this.capture_stop.lock().unwrap() = Some(session.stop.clone());
    if cancel.load(Ordering::Acquire) { session.request_stop(); }
    else if std::mem::take(first) { this.view.lock().unwrap().audio_status = "Слушаю. Нажми «Получить ответ», когда понадобится ответ модели.".into(); this.emit(app); }
    this.change_issues(app, |issues| issues.capture = false);
    journal::write(journal::Part::Sound, "захват начат", &[("копии", yes_no(early_copies))]);
    let (mut failed, mut last_level) = (None, Instant::now());
    while let Ok(event) = session.receiver.recv() {
        match event {
            audio::AudioEvent::Segment(segment) => {
                if this.closing.load(Ordering::Acquire) { continue; }
                if segment.sample_rate != audio::SAMPLE_RATE || segment.ready_at < segment.started_at {
                    // The fragment is left out: the next phrase of its source may lack its start.
                    queue.mark_arriving(segment.source);
                    journal::write(journal::Part::Sound, "некорректный фрагмент",
                        &[("источник", journal::source(segment.source).to_owned()), ("частота", segment.sample_rate.to_string())]);
                    this.warn_listening(app, "Звуковой фрагмент повреждён: часть речи пропущена".into());
                    continue;
                }
                if let Some(dropped) = queue.push_phrase(segment) {
                    journal::write(journal::Part::Listening, "пропуск", &[("фраз", dropped.phrases.to_string()), ("звук", journal::sound(dropped.sound))]);
                    this.warn_listening(app, "Распознавание не успевает: часть речи пропущена".into());
                }
                this.track_waiting(app, queue);
            }
            // Only a head start for the recogniser: it never fills the queue of phrases.
            audio::AudioEvent::Early(copy) => { if !this.closing.load(Ordering::Acquire) { queue.offer_early(copy); } }
            audio::AudioEvent::Level { source, dbfs } => {
                let level = 10.0_f32.powf(dbfs / 20.0).clamp(0.0, 1.0);
                let mut view = this.view.lock().unwrap();
                let slot = match source { audio::AudioSource::Microphone => &mut view.levels.microphone, audio::AudioSource::System => &mut view.levels.system };
                // A source without a device stays empty until its device opens.
                if slot.is_some() { *slot = Some(level); }
                drop(view);
                if last_level.elapsed().as_millis() >= 100 { last_level = Instant::now(); this.emit(app); }
            }
            // The capture stops by itself after an error: no stop to ask for.
            audio::AudioEvent::Error(error) => failed = Some(error),
            #[cfg(windows)]
            audio::AudioEvent::Route { source, devices, status } => {
                journal::write(journal::Part::Sound, "устройства", &[("источник", journal::source(source).to_owned()), ("устройств", devices.len().to_string())]);
                let level = if devices.is_empty() { None } else { Some(0.0) };
                let mut view = this.view.lock().unwrap();
                match source {
                    audio::AudioSource::Microphone => { view.microphone_status = Some(status); view.levels.microphone = level; }
                    audio::AudioSource::System => { view.system_output_status = Some(status); view.levels.system = level; }
                }
                drop(view); this.emit(app);
            }
            audio::AudioEvent::Warning(message) => this.warn_listening(app, message),
            audio::AudioEvent::Stopped => break,
        }
    }
    let joined = session.join();
    match failed { Some(error) => Err(error), None => joined }
}

/// Keep a single ordered publication path for the room, even with both sources decoding on the GPU.
fn spawn_decoder(this: Arc<Backend>, app: tauri::AppHandle, queue: Arc<early::WorkQueue>,
    failure: Arc<Mutex<Option<String>>>, parallel: bool) -> std::thread::JoinHandle<DecoderEnd> {
    std::thread::Builder::new().name("decoder".into()).spawn(move || {
        let end = Mutex::new(DecoderEnd::default());
        let lane = |source, mut decoder: listening::Decoder<LiveWhisper>| {
            let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                while let Some((job, turn)) = queue.next_for(source) {
                    let taken = Instant::now();
                    this.track_waiting(&app, &queue);
                    if this.closing.load(Ordering::Acquire) || failure.lock().unwrap().is_some() {
                        queue.abort();
                        break;
                    }
                    // Read anew for every phrase: the terms and the language may change while the capture runs.
                    let global = this.view.lock().unwrap().settings.whisper_hint.clone();
                    let (hint, language) = this.session.lock().unwrap().recognition(&global);
                    let (waited, length) = match &job {
                        early::Job::Phrase(p) => (taken.saturating_duration_since(p.ready_at), Some(early::length(p))),
                        early::Job::Early(_) => (Duration::ZERO, None),
                    };
                    let decoding = Instant::now();
                    let result = decoder.decode(job, &hint, language);
                    let duration = decoding.elapsed();
                    turn.wait();
                    match result {
                        listening::Outcome::Heard(heard) => {
                            show_phrase(&this, &app, heard, waited, duration, &mut end.lock().unwrap().unsaved);
                        }
                        listening::Outcome::Nothing => {}
                        listening::Outcome::Skipped { .. } => this.warn_listening(&app, "Whisper не смог расшифровать фразу: часть речи пропущена".into()),
                        listening::Outcome::Stop(message) => {
                            if let Some(sound) = length {
                                journal::write(journal::Part::Listening, "не расшифровано", &[("фраз", "1".into()), ("звук", journal::sound(sound))]);
                            }
                            this.view.lock().unwrap().audio_ready = false;
                            failure.lock().unwrap().get_or_insert(message);
                            end.lock().unwrap().whisper_gave_up = true;
                            queue.abort();
                            this.stop_capture();
                            break;
                        }
                    }
                }
            }));
            if decoded.is_err() {
                queue.abort();
                failure.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get_or_insert_with(|| "Поток распознавания неожиданно завершился".into());
                this.stop_capture();
            }
        };
        let live = || LiveWhisper { this: this.clone(), app: app.clone() };
        let first = listening::Decoder::new(live(), queue.clone());
        if parallel {
            let second = first.partner(live());
            std::thread::scope(|scope| {
                scope.spawn(|| lane(Some(audio::AudioSource::Microphone), second));
                lane(Some(audio::AudioSource::System), first);
            });
        } else {
            lane(None, first);
        }
        end.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner)
    }).expect("failed to spawn thread")
}

/// A decoded phrase goes to the window and the room, then to the journal without its text. A failed save leaves
/// the phrase on screen and in memory and warns; the next save that works takes the warning back.
/// `unsaved`: why the last save failed, while no save has worked since.
fn show_phrase(this: &Backend, app: &tauri::AppHandle, heard: early::Heard, waited: Duration, whisper: Duration, unsaved: &mut Option<String>) {
    let early::Heard { phrase, result, early_text } = heard;
    let letters = result.text.trim().chars().count();
    let (mut shown_after, mut saving) = (None, None);
    if letters > 0 {
        let source = match phrase.source { audio::AudioSource::Microphone => "microphone", audio::AudioSource::System => "system" };
        let text = if phrase.unreliable { format!("{UNRELIABLE_MARK} {}", result.text) } else { result.text };
        let mut room = this.session.lock().unwrap();
        let mut writing = None;
        // The window learns about the phrase before the disk does. The room stays locked from
        // the one to the other, so translation and compression cannot come in between.
        // `emit` only hands the state to the window. It must never wait for the main thread
        // here: a command of the window may be waiting for this very lock.
        let saved = room.add_speech_shown(source, &text, &result.language, phrase.speech_end, |room| {
            this.sync_room(room);
            let after = phrase.speech_end.elapsed();
            this.view.lock().unwrap().audio_status = format!("Последняя фраза появилась через {:.2} с", after.as_secs_f64());
            this.emit(app);
            shown_after = Some(after);
            writing = Some(Instant::now());
        });
        let written = writing.map(|from: Instant| from.elapsed());
        let saved = this.sync_saved_room(&room, saved);
        let room_id = room_id_of(&room);
        drop(room);
        match saved {
            // No new entry to persist.
            Ok(false) => {}
            Ok(true) => {
                saving = written;
                if let Some(reason) = unsaved.take() { save_recovered(this, app, &reason, room_id); }
                this.turns.wake();
            }
            Err(error) => {
                journal::write(journal::Part::Room, "сохранение не удалось", &[("комната", room_id), ("причина", error.clone())]);
                this.warn_listening(app, unsaved_warning(&error));
                *unsaved = Some(error);
                // The phrase is in memory all the same, and translation has learned of it.
                this.turns.wake();
            }
        }
    }
    journal::phrase(&journal::PhraseLine { source: phrase.source, sound: early::length(&phrase), waited, whisper, early_text,
        shown_after, letters, saving });
    // How often the pause after a phrase is quiet enough for an early copy, and what that saves.
    // The text of the phrase is never written here.
    audio::audio_diagnostic(serde_json::json!({"pid": std::process::id(), "phrase": {
        "source": phrase.source, "seconds": phrase.samples.len() as f64 / audio::SAMPLE_RATE as f64,
        "early_copy": phrase.early.is_some(), "early_text": early_text,
        "shown_after_ms": shown_after.map(|after: Duration| after.as_secs_f64() * 1000.0)}}));
}

/// The id of the open room, as the journal names a room.
fn room_id_of(session: &RoomSession) -> String { session.room.as_ref().map(|room| room.id.clone()).unwrap_or_default() }

/// The warning of a save that failed while listening goes on. The next save that works takes back this very text.
fn unsaved_warning(reason: &str) -> String {
    format!("Не удалось сохранить комнату: {reason}. Запись продолжается, сохраню вместе со следующей фразой.")
}

/// A save worked after `reason` had made one fail: its warning goes, and the journal says so.
fn save_recovered(this: &Backend, app: &tauri::AppHandle, reason: &str, room: String) {
    this.view.lock().unwrap().withdraw_listening_warning(&unsaved_warning(reason));
    this.emit(app);
    journal::write(journal::Part::Room, "сохранение восстановлено", &[("комната", room)]);
}

/// One more save once listening ends, after the last save failed for `reason`. None: saved now. Some: why it failed again.
fn save_again(this: &Backend, app: &tauri::AppHandle, reason: String) -> Option<String> {
    let (saved, room) = {
        let mut session = this.session.lock().unwrap();
        let saved = session.save();
        (this.sync_saved_room(&session, saved), room_id_of(&session))
    };
    match saved {
        Ok(()) => { save_recovered(this, app, &reason, room); None }
        Err(error) => {
            journal::write(journal::Part::Room, "сохранение не удалось", &[("комната", room), ("причина", error.clone())]);
            Some(error)
        }
    }
}

/// Waits for the recogniser to decode what is left. Once the window is to close, no longer than `CLOSE_WAIT`:
/// then what still waits is dropped, and only the phrase on its way is finished.
fn wait_for_decoder(this: &Backend, queue: &early::WorkQueue, decoder: std::thread::JoinHandle<DecoderEnd>) -> Result<DecoderEnd, String> {
    let mut closing_since = None;
    while !decoder.is_finished() {
        if this.close_requested.load(Ordering::Acquire) {
            let since: Instant = *closing_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= listening::CLOSE_WAIT {
                let left = queue.drain();
                journal::write(journal::Part::Listening, "не расшифровано при закрытии", &[("фраз", left.phrases.to_string()), ("звук", journal::sound(left.sound))]);
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    decoder.join().map_err(|_| "Поток распознавания неожиданно завершился".to_string())
}

/// The end of listening: the status, the red bar and the journal; Whisper prepared anew if it gave up
/// and the app is not closing; the window closed if it waited for this.
fn end_listening(this: &Arc<Backend>, app: &tauri::AppHandle, error: Option<String>, end: DecoderEnd) {
    *this.capture_stop.lock().unwrap() = None;
    *this.capture_cancel.lock().unwrap() = None;
    {
        // No new background compression; the one on its way finishes and saves.
        let mut session = this.session.lock().unwrap();
        session.compactor.set_listening(false);
        this.sync_room(&session);
    }
    let reason = if error.is_some() { "ошибка" } else if this.closes() { "закрытие" } else { "кнопка" };
    let mut details = vec![("причина", reason.to_owned())];
    if let Some(error) = &error { details.push(("ошибка", error.clone())); }
    let (status, bar) = listening::end_of_listening(error, end.unsaved);
    this.view.lock().unwrap().listening_ended(status, bar);
    this.emit(app);
    journal::write(journal::Part::Listening, "окончено", &details);
    // Whisper is prepared anew in the background, as at the start of the app, only when the app is not closing:
    // no Whisper starts after a close.
    if end.whisper_gave_up && !this.closes() { this.prepare_audio(app.clone()); }
    if this.close_requested.load(Ordering::Acquire) {
        if let Some(window) = app.get_webview_window("main") { let _ = window.close(); }
    }
}

/// A flag as the journal writes it.
fn yes_no(value: bool) -> String { if value { "да" } else { "нет" }.to_owned() }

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
    // The line under the button says what is left: the queue is decoded to the end.
    backend.change_issues(&app, |issues| issues.stopping = true);
}

#[tauri::command]
fn request_answer(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>, detailed: Option<bool>) -> Result<(), String> {
    begin_generation(app, backend.inner().clone(), false, detailed.unwrap_or(false))
}

#[tauri::command]
fn summarize_room(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    // A summary keeps its thinking and has no line about brevity.
    begin_generation(app, backend.inner().clone(), true, true)
}

/// Why the card of the chosen service cannot take an answer or a summary now, or None.
fn not_ready(provider: ProviderId, card: &ProviderState) -> Option<&'static str> {
    match provider {
        ProviderId::Chatgpt if !card.connected || !card.budget_confirmed => Some("Подключи ChatGPT и подтверди лимит подписки"),
        // There is no checkbox while Claude Code says Extra usage is on.
        ProviderId::Claude if card.extra_usage == providers::ExtraUsage::On => Some(providers::EXTRA_USAGE_ON),
        ProviderId::Claude if !card.connected || !card.budget_confirmed => Some("Подключи Claude Code и подтверди отключение дополнительного использования"),
        _ => None,
    }
}

/// What goes after the task on the first line of a request: an answer's line of its kind and the note about screenshots.
/// A summary is requested as detailed but keeps its own task with nothing after it.
fn task_note(summary: bool, detailed: bool, screenshots: &str) -> String {
    if summary { String::new() } else { context::answer_note(detailed, screenshots) }
}

/// `detailed`: Claude thinks and no line asks for brevity. A fast answer is the opposite; a summary is always detailed.
fn begin_generation(app: tauri::AppHandle, this: Arc<Backend>, summary: bool, detailed: bool) -> Result<(), String> {
    let (provider, cancel, budget, chosen_model) = {
        let mut view = this.view.lock().unwrap();
        let provider = provider_id(&view.settings.provider)?;
        if view.busy || this.close_requested.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire) { return Err("Дождись окончания запроса".into()); }
        if view.active_room_id.is_none() || view.history_total == 0 { return Err("Сначала сохрани реплику или включи расшифровку".into()); }
        if summary && view.listening { return Err("Останови расшифровку, чтобы подвести итог".into()); }
        let selected = Backend::provider_ui(&mut view, provider);
        if selected.loading || selected.auth_pending { return Err("Дождись входа в выбранный сервис или выбери другой".into()); }
        let model = selected.selected_model.clone().ok_or("Выбери доступную модель")?;
        if let Some(refusal) = not_ready(provider, selected) { return Err(refusal.into()); }
        let budget = providers::input_budget(selected.models.iter().find(|m| m.id == model).and_then(|m| m.context_window));
        let cancel = Arc::new(AtomicBool::new(false));
        *this.answer_cancel.lock().unwrap() = cancel.clone();
        view.busy = true; view.summary_busy = summary; view.clear_error_for_request();
        view.context_status = if summary { "Подвожу итог комнаты…" } else { "Собираю реплики для ответа…" }.into();
        if !summary { view.answer = AnswerState { model: Some(model.clone()), streaming: true, ..Default::default() }; }
        (provider, cancel, budget, model)
    };
    this.emit(&app);
    tauri::async_runtime::spawn(async move {
        // The answer owns the service: a translation request on its way is cancelled and goes again after it.
        // A background compression of Claude or ChatGPT goes on beside the answer.
        let turn = this.turns.hold_for_answer(provider).await;
        let stream_app = app.clone(); let stream_this = this.clone(); let stream_cancel = cancel.clone();
        let started = Instant::now();
        let on_delta: providers::DeltaSink = Arc::new(move |text| {
            if summary || stream_cancel.load(Ordering::Acquire) || stream_this.closing.load(Ordering::Acquire) { return; }
            let mut view = stream_this.view.lock().unwrap();
            if !text.is_empty() && view.answer.first_token_ms.is_none() { view.answer.first_token_ms = Some(started.elapsed().as_secs_f64() * 1000.0); }
            view.answer.text.push_str(&text); drop(view); stream_this.emit(&stream_app);
        });
        // What the journal line of this request counts: sizes only, never the text.
        let (mut request_bytes, mut picture_count, mut letters) = (0usize, 0usize, 0usize);
        let result: Result<(), String> = async {
            let (room, store) = { let session = this.session.lock().unwrap(); (session.room.clone().ok_or("Комната не открыта")?, session.store.clone()) };
            // An answer shows the model the screenshots it has not seen; a summary works with the text.
            let (images, note, seen) = if summary { (Vec::new(), String::new(), false) } else { screenshots_for(&store, &room, provider) };
            // The budget counts the whole note.
            let note = task_note(summary, detailed, &note);
            let budget = budget.saturating_sub(images.len() * screenshot::BUDGET_PER_PICTURE + note.len() + 1);
            let (prompt, through) = prepare_context(&this, &app, provider, &cancel, budget, summary, room).await?;
            let prompt = context::with_task_note(&prompt, &note);
            check_generation(&this, &cancel)?;
            // Explicit room history is authoritative; CLI hidden history must not leak between tasks.
            this.clients().reset_context(provider).await?;
            check_generation(&this, &cancel)?;
            (request_bytes, picture_count) = (prompt.len(), images.len());
            let answer = this.clients().answer(provider, &prompt, &images, on_delta, cancel.clone(), detailed).await?;
            letters = answer.text.chars().count();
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
            // A background compression may hold the client for a moment: the catalog waits for it.
            if let Ok(catalog) = this.clients().settled_catalog(provider).await { this.apply_catalog(provider, catalog); }
        } else {
            // The answer may have told the real window of the model: from now on the budget counts with it.
            this.learn_windows(provider).await;
        }
        drop(turn);
        // The successful save is the commit point; a later click cannot turn it into a cancellation.
        let cancelled = result.as_ref().err().is_some_and(|error| error == "Запрос отменён");
        {
            let first = if summary { None } else { this.view.lock().unwrap().answer.first_token_ms };
            let mut details = vec![("сервис", service_name(provider).to_string()), ("модель", chosen_model)];
            if !summary { details.push(("режим", if detailed { "подробный" } else { "быстрый" }.to_string())); }
            details.extend([
                ("запрос", format!("{request_bytes}Б")), ("снимков", picture_count.to_string()),
                ("первые_слова", first.map_or("нет".to_string(), |ms| journal::seconds(Duration::from_secs_f64(ms / 1000.0)))),
                ("всего", journal::seconds(started.elapsed())), ("знаков", letters.to_string()),
                ("исход", if cancelled { "отменён" } else if result.is_err() { "ошибка" } else { "готов" }.to_string()),
            ]);
            if let (false, Err(error)) = (cancelled, &result) { details.push(("ошибка", error.clone())); }
            journal::write(journal::Part::Answer, if summary { "итог" } else { "ответ" }, &details);
        }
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
    let checkpoint = context::MemoryCheckpoint { memory: room.memory.clone(), through: room.memory_through };
    // The usual way during a call: the background compression already keeps the request within the window.
    if let Some(prompt) = context::ready_prompt(&room.entries, &checkpoint, budget, summary, &room.prep) {
        return Ok((prompt, entry_count));
    }
    // The button compresses itself. It waits for a background compression on its way, and none begins until it ends.
    let _button = this.turns.await_compaction(provider, || cancel.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire)).await?;
    // Meanwhile the background compression may have moved the memory on: the fresh one, while it is still this room's.
    let checkpoint = {
        let session = this.session.lock().unwrap();
        session.room.as_ref().filter(|open| open.id == room.id && open.memory_through <= entry_count)
            .map(|open| context::MemoryCheckpoint { memory: open.memory.clone(), through: open.memory_through })
            .unwrap_or(checkpoint)
    };
    let prepared = context::prepare_with(room.entries, checkpoint, budget, summary, &room.prep,
        |chunk| {
            let this = this.clone(); let app = app.clone(); let cancel = cancel.clone();
            async move {
                check_generation(&this, &cancel)?;
                this.view.lock().unwrap().context_status = format!("Сжимаю историю · часть {}, реплика {} из {}", chunk.id,
                    (chunk.to_entry + usize::from(chunk.to_byte > 0)).min(entry_count), entry_count);
                this.emit(&app);
                this.clients().compress(provider, &chunk.prompt, cancel).await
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
fn open_journal_folder(app: tauri::AppHandle) -> Result<(), String> {
    let folder = journal::folder().ok_or("Не удалось открыть папку журнала: журнал не включён")?;
    fs::create_dir_all(&folder).map_err(|error| format!("Не удалось открыть папку журнала: {error}"))?;
    app.opener().open_path(folder.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|error| format!("Не удалось открыть папку журнала: {error}"))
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
        journal::write(journal::Part::Keys, "нет глобальных сочетаний", &[("причина", "Wayland".into())]);
        backend.view.lock().unwrap().hotkey_error = Some("В Wayland открой настройки или создай комнату кнопкой в окне. Глобальные сочетания доступны в X11.".into());
        return;
    }
    let listener = backend.clone();
    let plugin = tauri_plugin_global_shortcut::Builder::new().with_handler(move |app, shortcut, event| {
        let Some(action) = hotkeys::action(shortcut, event.state()) else { return; };
        if listener.closing.load(Ordering::Acquire) || listener.close_requested.load(Ordering::Acquire) { return; }
        match action {
            hotkeys::HotkeyAction::ShowWindow => {
                if let Err(error) = show_main_window(app) { listener.fail(app, error); }
            }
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
        journal::write(journal::Part::Keys, "недоступны", &[("причина", error.to_string())]);
        backend.view.lock().unwrap().hotkey_error = Some(format!("Горячие клавиши недоступны: {error}"));
        return;
    }
    let mut failures = Vec::new();
    for (shortcut, _, label) in hotkeys::bindings() {
        if let Err(error) = app.global_shortcut().register(shortcut) {
            journal::write(journal::Part::Keys, "не зарегистрировано", &[("сочетание", label.to_string()), ("причина", error.to_string())]);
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
                let view = backend.view.lock().unwrap();
                backend.close_requested.store(true, Ordering::Release);
                if view.listening { api.prevent_close(); true } else { false }
            };
            if drain_capture {
                // Listening closes the window once the queue is decoded, or `CLOSE_WAIT` has passed.
                backend.stop_capture();
                backend.change_issues(window.app_handle(), |issues| issues.stopping = true);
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
            set_room_language, set_room_translation, set_room_prep, continue_translation, translate_missed, select_translation_model,
            open_journal_folder])
        .setup(|app| {
            let workspace = workspace_path();
            let config_dir = app.path().app_config_dir()?;
            fs::create_dir_all(&config_dir)?;
            journal::init(config_dir.join("logs"));
            journal::catch_panics();
            journal::write(journal::Part::App, "запуск", &[
                ("версия", env!("CARGO_PKG_VERSION").to_string()),
                ("система", format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)),
            ]);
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
            spawn_compaction(backend.clone(), app.handle().clone());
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
            journal::write(journal::Part::App, "закрытие", &[]);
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
    fn a_refused_background_request_shows_on_the_card_unless_a_login_owns_it() {
        let ready = || ProviderState { connected: true, budget_confirmed: true, selected_model: Some("claude-example".into()),
            models: vec![UiModel { id: "claude-example".into(), name: "Claude".into(), context_window: None }],
            status: "Моделей: 1 · готово".into(), ..Default::default() };
        // The service turned the login down: the card says so, as after a refused answer.
        let logged_out = Catalog { connected: false, ..Default::default() };
        let mut card = ready();
        show_background_refusal(&mut card, ProviderId::Claude, logged_out.clone());
        assert_eq!((card.connected, card.status.as_str()), (false, "Нужно войти"));
        // A login or a check of the connection owns the card: the refusal leaves it alone.
        for (loading, auth_pending) in [(true, false), (false, true)] {
            let mut card = ProviderState { loading, auth_pending, status: "Проверяю подключение…".into(), ..ready() };
            show_background_refusal(&mut card, ProviderId::Claude, logged_out.clone());
            assert_eq!((card.loading, card.auth_pending, card.connected, card.status.as_str()), (loading, auth_pending, true, "Проверяю подключение…"));
        }
    }
    #[test]
    fn background_compression_asks_what_the_answer_button_asks() {
        let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
        view.settings.provider = "claude".into();
        view.providers.claude = ProviderState { connected: true, budget_confirmed: true, selected_model: Some("sonnet".into()),
            models: vec![UiModel { id: "sonnet".into(), name: "Sonnet".into(), context_window: Some(200_000) }], ..Default::default() };
        assert_eq!(compaction_service(&view), Some((ProviderId::Claude, 160_000)));
        view.busy = true;
        assert_eq!(compaction_service(&view), Some((ProviderId::Claude, 160_000)), "сжатие идёт и во время ответа");
        view.providers.claude.budget_confirmed = false;
        assert_eq!(compaction_service(&view), None);
        view.providers.claude.budget_confirmed = true;
        view.providers.claude.loading = true;
        assert_eq!(compaction_service(&view), None);
        view.settings.provider = "antigravity".into();
        view.providers.antigravity = ProviderState { selected_model: Some("agy".into()),
            models: vec![UiModel { id: "agy".into(), name: "Agy".into(), context_window: None }], ..Default::default() };
        assert_eq!(compaction_service(&view), Some((ProviderId::Antigravity, 52_428)));
    }
    #[test]
    fn a_learned_window_changes_only_the_window_on_the_card() {
        let model = |id: &str, name: &str| UiModel { id: id.into(), name: name.into(), context_window: None };
        let mut card = ProviderState { connected: true, budget_confirmed: true, selected_model: Some("sonnet".into()),
            status: "Моделей: 2 · готово".into(), models: vec![model("sonnet", "Sonnet"), model("opus", "Opus")], ..Default::default() };
        let catalog = Catalog { models: vec![providers::ModelOption { id: "sonnet".into(), name: "Другое имя".into(), context_window: Some(200_000) }], ..Default::default() };
        take_windows(&mut card, &catalog);
        assert_eq!(card.models.iter().map(|m| m.context_window).collect::<Vec<_>>(), [Some(200_000), None]);
        assert_eq!((card.models[0].name.as_str(), card.connected, card.budget_confirmed, card.selected_model.as_deref(), card.status.as_str()),
            ("Sonnet", true, true, Some("sonnet"), "Моделей: 2 · готово"));
    }
    #[test]
    fn the_answer_button_names_extra_usage_that_is_on() {
        use providers::ExtraUsage;
        let card = |extra_usage, budget_confirmed| ProviderState { connected: true, budget_confirmed, extra_usage, ..Default::default() };
        assert_eq!(not_ready(ProviderId::Claude, &card(ExtraUsage::On, false)), Some(providers::EXTRA_USAGE_ON));
        assert_eq!(not_ready(ProviderId::Claude, &card(ExtraUsage::Unknown, false)),
            Some("Подключи Claude Code и подтверди отключение дополнительного использования"));
        assert_eq!(not_ready(ProviderId::Claude, &card(ExtraUsage::Off, true)), None);
        assert_eq!(not_ready(ProviderId::Chatgpt, &card(ExtraUsage::Unknown, false)), Some("Подключи ChatGPT и подтверди лимит подписки"));
        assert_eq!(not_ready(ProviderId::Antigravity, &ProviderState::default()), None);
    }
    #[test]
    fn the_claude_card_carries_what_claude_code_said_about_extra_usage() {
        use providers::ExtraUsage;
        let catalog = |extra_usage, budget_confirmed| Catalog { connected: true, budget_confirmed, extra_usage, selected: Some("sonnet".into()),
            models: vec![providers::ModelOption { id: "sonnet".into(), name: "Sonnet".into(), context_window: None }], ..Default::default() };
        let mut card = ProviderState::default();
        show_catalog(&mut card, ProviderId::Claude, catalog(ExtraUsage::On, false));
        assert_eq!((card.extra_usage, card.status.as_str()), (ExtraUsage::On, providers::EXTRA_USAGE_ON));
        show_catalog(&mut card, ProviderId::Claude, catalog(ExtraUsage::Off, true));
        assert_eq!((card.extra_usage, card.status.as_str()), (ExtraUsage::Off, "Моделей: 1 · готово"));
        show_catalog(&mut card, ProviderId::Claude, catalog(ExtraUsage::Unknown, false));
        assert_eq!((card.extra_usage, card.status.as_str()), (ExtraUsage::Unknown, "Ты вошёл в аккаунт. Проверь лимиты подписки."));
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
        tokio::time::timeout(Duration::from_secs(1), turns.translate.notified()).await.expect("конец ответа будит перевод");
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

    const BUDGET: usize = 52_428;
    /// A room past the threshold of background compression, with listening on.
    fn long_room() -> (PathBuf, Arc<Mutex<RoomSession>>, Turns) {
        let directory = std::env::temp_dir().join(format!("sobesednik-lanes-{:032x}", rand::random::<u128>()));
        let mut room = RoomSession::new(rooms::RoomStore::open(directory.clone()).unwrap());
        room.create().unwrap();
        for index in 0..200 { room.add_utterance("user", &format!("{index}: {}", "слово ".repeat(25)), Instant::now()).unwrap(); }
        room.compactor.set_listening(true);
        let session = Arc::new(Mutex::new(room));
        let turns = Turns::new(session.clone());
        (directory, session, turns)
    }

    #[tokio::test]
    async fn an_answer_does_not_wait_for_a_background_compression() {
        let (directory, session, turns) = long_room();
        let lane = turns.try_compaction(ProviderId::Claude).expect("дорожка свободна");
        let job = session.lock().unwrap().next_compaction(ProviderId::Claude, BUDGET).expect("история перешла порог");
        let answer = tokio::time::timeout(Duration::from_secs(1), turns.hold_for_answer(ProviderId::Claude)).await.expect("ответ не ждёт сжатия");
        assert!(!job.cancel.load(Ordering::Acquire), "ответ не отменяет сжатие");
        assert!(turns.try_compaction(ProviderId::Claude).is_none(), "второе сжатие не начинается");
        drop(answer);
        // A change of connection cancels the compression, waits for its end and starts no other.
        let change = tokio::spawn({ let turns = turns.clone(); async move { turns.hold(ProviderId::Claude).await } });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(job.cancel.load(Ordering::Acquire) && !change.is_finished());
        session.lock().unwrap().finish_compaction(&job, Err("Запрос отменён".into()));
        drop(lane);
        let change = tokio::time::timeout(Duration::from_secs(1), change).await.expect("подключение меняется после сжатия").unwrap();
        assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, BUDGET).is_none(), "пока меняется подключение, сжатие не начинается");
        drop(change);
        assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, BUDGET).is_some());
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn the_button_waits_for_a_running_compression_instead_of_starting_another() {
        let (directory, session, turns) = long_room();
        let lane = turns.try_compaction(ProviderId::Claude).unwrap();
        let waiting = tokio::spawn({ let turns = turns.clone(); async move { turns.await_compaction(ProviderId::Claude, || false).await } });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!waiting.is_finished(), "кнопка ждёт идущее сжатие");
        assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, BUDGET).is_none(), "пока ждёт кнопка, новое сжатие не начинается");
        drop(lane);
        let button = tokio::time::timeout(Duration::from_secs(1), waiting).await.expect("кнопка дождалась").unwrap().unwrap();
        assert!(turns.try_compaction(ProviderId::Claude).is_none(), "кнопка держит дорожку");
        // The end of the background job already woke the loop: that wake is used up first.
        let _ = tokio::time::timeout(Duration::from_millis(50), turns.compact.notified()).await;
        drop(button);
        tokio::time::timeout(Duration::from_secs(1), turns.compact.notified()).await.expect("конец кнопки будит фоновое сжатие");
        assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, BUDGET).is_some());
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn waiting_for_the_compression_stops_when_the_answer_is_cancelled() {
        let (directory, session, turns) = long_room();
        let lane = turns.try_compaction(ProviderId::Claude).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let waiting = tokio::spawn({
            let turns = turns.clone(); let cancel = cancel.clone();
            async move { turns.await_compaction(ProviderId::Claude, move || cancel.load(Ordering::Acquire)).await.map(drop) }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        cancel.store(true, Ordering::Release);
        let stopped = tokio::time::timeout(Duration::from_secs(1), waiting).await.expect("отмена прекращает ожидание").unwrap();
        assert_eq!(stopped.unwrap_err(), "Запрос отменён");
        drop(lane);
        assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, BUDGET).is_some(), "отменённая кнопка не держит сжатие");
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn an_antigravity_compression_gives_way_to_an_answer() {
        let (directory, session, turns) = long_room();
        let lane = turns.try_compaction(ProviderId::Antigravity).expect("сервис свободен");
        let job = session.lock().unwrap().next_compaction(ProviderId::Antigravity, BUDGET).unwrap();
        assert!(turns.try_translation(ProviderId::Antigravity).is_none(), "у Antigravity один запрос за раз");
        let answer = tokio::spawn({ let turns = turns.clone(); async move { turns.hold_for_answer(ProviderId::Antigravity).await } });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(job.cancel.load(Ordering::Acquire), "ответ отменяет сжатие");
        drop(lane);
        drop(tokio::time::timeout(Duration::from_secs(1), answer).await.expect("ответ получил сервис").unwrap());
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn a_compression_loop_with_nothing_to_do_does_not_wake_itself() {
        let (directory, session, turns) = long_room();
        session.lock().unwrap().compactor.set_listening(false);
        assert!(turns.background_job(ProviderId::Claude, BUDGET).is_none(), "без расшифровки сжатия нет");
        // The loop asks after every wake: an empty try that woke it would bring it back at once, without end.
        assert!(tokio::time::timeout(Duration::from_millis(100), turns.compact.notified()).await.is_err(), "пустая попытка не будит сжатие");
        assert!(tokio::time::timeout(Duration::from_millis(100), turns.translate.notified()).await.is_err(), "пустая попытка не будит перевод");
        assert!(turns.try_compaction(ProviderId::Claude).is_some(), "дорожка снова свободна");
        let _ = tokio::time::timeout(Duration::from_millis(50), turns.compact.notified()).await;
        session.lock().unwrap().compactor.set_listening(true);
        let (lane, job) = turns.background_job(ProviderId::Claude, BUDGET).expect("история перешла порог");
        session.lock().unwrap().finish_compaction(&job, Ok(()));
        drop(lane);
        tokio::time::timeout(Duration::from_secs(1), turns.compact.notified()).await.expect("конец сжатия будит цикл");
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn a_compression_sends_no_new_part_once_listening_stops() {
        let (directory, session, turns) = long_room();
        // A smaller window: the beginning of the room takes several parts.
        let job = session.lock().unwrap().next_compaction(ProviderId::Claude, 30_000).expect("история перешла порог");
        let sent = std::sync::atomic::AtomicUsize::new(0);
        let result = compress_job(&session, &job,
            |_prompt, _cancel| {
                sent.fetch_add(1, Ordering::SeqCst);
                // The user stops listening while the first part is on its way: that part finishes and is saved.
                session.lock().unwrap().compactor.set_listening(false);
                async { Ok("Память о начале разговора".to_string()) }
            },
            |_, saved| saved, || {}, || false).await;
        assert_eq!(sent.load(Ordering::SeqCst), 1, "после остановки расшифровки новая часть не уходит");
        assert_eq!(result.unwrap_err(), "Запрос отменён");
        assert!(job.cancel.load(Ordering::Acquire), "задание кончается отменённым, а не отказом сервиса");
        assert!(session.lock().unwrap().room.as_ref().unwrap().memory_through > 0, "готовая часть сохранена");
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn an_antigravity_compression_goes_once_translation_has_nothing_left() {
        let (directory, session, turns) = long_room();
        let batch = {
            let mut room = session.lock().unwrap();
            let id = room.room.as_ref().unwrap().id.clone();
            room.set_translate(&id, true).unwrap();
            room.add_speech("system", "How are you?", "en", Instant::now()).unwrap();
            room.next_translation(ProviderId::Antigravity).expect("фраза ждёт перевода")
        };
        // While the phrase is translated, Antigravity does not compress.
        assert!(session.lock().unwrap().next_compaction(ProviderId::Antigravity, BUDGET).is_none());
        let reply = format!("{{\"{}\":\"Как дела?\"}}", batch.ids[0]);
        session.lock().unwrap().finish_translation(&batch, Outcome::Reply(reply)).unwrap();
        // The translation loop finds nothing more to send and gives the service back.
        let gate = turns.try_translation(ProviderId::Antigravity).expect("сервис свободен");
        assert!(session.lock().unwrap().next_translation(ProviderId::Antigravity).is_none());
        turns.translation_idle(ProviderId::Antigravity, gate);
        tokio::time::timeout(Duration::from_secs(1), turns.compact.notified()).await.expect("сжатие получает очередь без новой фразы");
        assert!(turns.background_job(ProviderId::Antigravity, BUDGET).is_some(), "и начинается");
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn an_antigravity_compression_try_gives_the_service_to_a_waiting_translation() {
        let (directory, session, turns) = long_room();
        {
            let mut room = session.lock().unwrap();
            let id = room.room.as_ref().unwrap().id.clone();
            room.set_translate(&id, true).unwrap();
            room.add_speech("system", "How are you?", "en", Instant::now()).unwrap();
        }
        // The phrase came while the try held the service: translation found it taken and waits for a wake.
        assert!(turns.background_job(ProviderId::Antigravity, BUDGET).is_none(), "пока перевод ждёт, сжатия нет");
        tokio::time::timeout(Duration::from_secs(1), turns.translate.notified()).await.expect("перевод получает сервис");
        // A translation that cannot go is not woken: the two loops would wake each other without end.
        session.lock().unwrap().translator.pause(ProviderId::Antigravity);
        assert!(turns.background_job(ProviderId::Antigravity, BUDGET).is_none());
        assert!(tokio::time::timeout(Duration::from_millis(100), turns.translate.notified()).await.is_err(), "перевод на паузе не будят");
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
    /// A summary is requested as detailed, but the line of a detailed answer is not for it.
    #[test]
    fn a_summary_carries_no_line_of_an_answer_after_its_task() {
        assert_eq!(task_note(true, true, ""), "");
        assert_eq!(task_note(false, true, ""), context::DEEPER_ANSWER);
        assert_eq!(task_note(false, false, ""), context::BRIEF_ANSWER);
    }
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
        assert!(note.contains("реплики #2, #3, #4 в истории") && note.contains("Остальные снимки (1) не приложены."), "{note}");
        assert!(seen);
        // A service without pictures leaves them for the next answer from one that sees them.
        let (images, note, seen) = screenshots_for(&session.store, &room, ProviderId::Antigravity);
        assert!(images.is_empty() && note.contains("не принимает изображения") && !seen, "{note}");
        // A lost picture stays behind, and the others still go.
        fs::remove_file(directory.join("screenshots").join(&room.id).join(room.entries[3].image.as_deref().unwrap())).unwrap();
        let (images, note, _) = screenshots_for(&session.store, &room, ProviderId::Chatgpt);
        assert_eq!(images, ["two", "four"].map(encoded));
        assert!(note.contains("реплики #2, #4 в истории") && note.contains("Остальные снимки (2) не приложены."), "{note}");
        drop(session); fs::remove_dir_all(directory).unwrap();
    }
}
