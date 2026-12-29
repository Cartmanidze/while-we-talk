mod audio;
mod core;
mod providers;
mod api_connections;
mod transcription;
mod rooms;
mod session;
mod context;
mod window_appearance;
mod answer_window;
mod hotkeys;
#[cfg(any(windows, test))]
mod lone_keys;
mod screenshot;
mod translation;
mod blocks;
mod compaction;
mod early;
mod journal;
mod listening;
mod connection;
mod recognition;
mod system_network;
mod model_download;
mod graphics_card;
mod turbo_files;
mod turbo_install;
mod turbo;
mod release;
mod update;
mod chats;

use crate::core::*;
use chats::{ChatInfo, Chats, LinkedChat, Program};
use connection::{Check, Link, Links, Phase, Wait};
use providers::{api::store::Store, Catalog, Failure, FailureKind, ProviderEvent, ProviderId, Providers};
use recognition::StartFailure;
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
    chats: Arc<Chats>,
    /// What is known about the connection of each service. Locked after `view`, never before it.
    links: Mutex<Links>,
    /// The list of models or the window with the services is on the screen.
    services_shown: AtomicBool,
    transcriber: Mutex<Option<Arc<Transcriber>>>,
    capture_stop: Mutex<Option<audio::CaptureStop>>,
    capture_cancel: Mutex<Option<Arc<AtomicBool>>>,
    answer_cancel: Mutex<Arc<AtomicBool>>,
    login_cancel: Mutex<HashMap<ProviderId, Arc<AtomicBool>>>,
    /// Stops what the form of a connection by a key has begun.
    api_try: Mutex<Arc<AtomicBool>>,
    closing: Arc<AtomicBool>,
    close_requested: AtomicBool,
    menu_requests: AtomicU64,
    audio_generation: AtomicU64,
    /// One start of recognition at a time.
    starts: recognition::StartGate,
    downloads: model_download::DownloadGate,
    turbo: turbo::Turbo,
    turbo_downloads: model_download::DownloadGate,
    updates: update::Updates,
    /// The window was closed by its cross or by the button of the update, and the room is saved. When Windows shuts down, the
    /// app ends without it.
    closed_by_person: AtomicBool,
    /// The installer of the update opens the app again.
    reopens: AtomicBool,
    audio_init_threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
    settings_file: PathBuf,
    /// Where the connections by a key lie, and the keys.
    connections: Store,
    settings_lock: Mutex<()>,
    /// The answer goes into its window or out of it: one change at a time.
    answer_moves: tokio::sync::Mutex<()>,
    /// The window with the answer has moved, and its place is not in the file yet.
    answer_place_waits: AtomicBool,
    #[cfg(windows)]
    lone_keys: Mutex<lone_keys::Switch<lone_keys::Watcher>>,
    places: recognition::Places,
    /// An earlier version ran recognition with what the person had set up by hand. Known until the app closes.
    by_hand: bool,
    /// A screenshot is being taken: a second press of the keys waits for it to finish.
    screenshot_busy: AtomicBool,
}

impl Backend {
    fn snapshot(&self) -> AppState {
        let mut state = self.view.lock().unwrap().clone();
        // These follow from the rest of the state, so they are worked out for each snapshot.
        state.turbo = self.turbo.view(&state);
        state.update = self.updates.view();
        show_chat_rooms(&mut state);
        state
    }
    fn emit(&self, app: &tauri::AppHandle) {
        let _ordered = self.emit_lock.lock().unwrap();
        #[cfg(windows)]
        self.follow_keys(app);
        if !self.closing.load(Ordering::Acquire) { let _ = app.emit("app-state", self.snapshot()); }
    }
    /// Ctrl and Alt of other programs are heard from the start of a talk to its end. The journal learns only that much.
    #[cfg(windows)]
    fn follow_keys(&self, app: &tauri::AppHandle) {
        let wanted = !self.closes() && hears_other_programs(&self.view.lock().unwrap());
        let app = app.clone();
        let change = self.lone_keys.lock().unwrap().follow(wanted, || lone_keys::Watcher::start(move |key| answer_to_key(&app, key)));
        match change {
            Some(lone_keys::Change::On) => journal::write(journal::Part::Keys, "Ctrl и Alt слышны в других программах", &[]),
            Some(lone_keys::Change::Off) => journal::write(journal::Part::Keys, "Ctrl и Alt больше не слышны", &[]),
            Some(lone_keys::Change::Refused(reason)) => {
                journal::write(journal::Part::Keys, "Ctrl и Alt недоступны", &[("причина", reason.clone())]);
                self.view.lock().unwrap().warn_listening(format!("Ctrl и Alt не сработают в других программах: {reason}"));
            }
            None => {}
        }
    }
    /// The answer goes into a window of its own, or back into the main one. `answer_out` says what is on the screen.
    async fn move_answer(&self, app: &tauri::AppHandle, out: bool) -> Result<(), String> {
        let _one = self.answer_moves.lock().await;
        if self.closes() { return Err(CLOSING_WINDOW.into()); }
        if !out { answer_window::close(app).await; }
        else if app.get_webview_window(answer_window::LABEL).is_none() {
            let saved = self.view.lock().unwrap().settings.answer_place;
            let handle = app.clone();
            let opened = answer_window::open(app, saved, move || {
                let this = handle.state::<Arc<Backend>>();
                if this.closes() { return Err(CLOSING_WINDOW.into()); }
                let view = this.view.lock().unwrap();
                Ok((view.settings.hide_from_capture, view.settings.window_opacity))
            }).await;
            if let Err(error) = opened {
                journal::write(journal::Part::App, "окно ответа не открылось", &[("причина", error.clone())]);
                self.view.lock().unwrap().settings.answer_out = false;
                self.emit(app);
                return Err(error);
            }
        }
        let saved = {
            let _write = self.settings_lock.lock().unwrap();
            let before = std::mem::replace(&mut self.view.lock().unwrap().settings.answer_out, out);
            if before == out { Ok(()) } else { self.persist_unlocked() }
        };
        self.emit(app);
        saved
    }
    /// The person moves the window with the answer or changes its size. The file gets the place once the hand has rested.
    fn answer_window_moved(self: &Arc<Self>, window: &tauri::Window) {
        let Some(place) = answer_window::place_of(window) else { return; };
        self.view.lock().unwrap().settings.answer_place = Some(place);
        if self.answer_place_waits.swap(true, Ordering::AcqRel) { return; }
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(700)).await;
            this.save_answer_place();
        });
    }
    /// Without the place the window opens where it stood before: not worth a message.
    fn save_answer_place(&self) {
        if !self.answer_place_waits.swap(false, Ordering::AcqRel) { return; }
        let _write = self.settings_lock.lock().unwrap();
        let _ = self.persist_unlocked();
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
            view.linked_chats = room.linked_chats.iter().map(|chat| self.chats.row(chat)).collect();
        } else {
            view.active_room_id = None; view.room_title.clear(); view.room_summary.clear();
            view.summary_stale = false; view.history_total = 0; view.history_limit = 200;
            view.transcript.clear(); view.answer = AnswerState::default(); view.focus_entry_id = None;
            view.room_language = SpeechLanguage::default(); view.room_translate = false;
            view.translation = TranslationView::default();
            view.room_prep = RoomPrep::default(); view.linked_chats.clear();
        }
        view.compaction = session.compaction_view();
    }
    /// Reads those of `links` that have changed and shows them. Takes a while: never in the thread of the window.
    fn refresh_chats(&self, app: &tauri::AppHandle, links: &[LinkedChat]) {
        self.chats.refresh(links);
        self.sync_room(&self.session.lock().unwrap());
        self.emit(app);
    }
    fn sync_saved_room<T, E>(&self, session: &RoomSession, result: Result<T, E>) -> Result<T, E> {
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
        let settings = self.view.lock().unwrap().settings.clone();
        write_settings(&self.settings_file, &self.connections, &settings)
    }
    /// An answer keeps the service and the model it began with.
    fn refuse_during_answer(&self, view: &AppState) -> Result<(), String> {
        if view.busy || self.closes() { Err(BUSY.into()) } else { Ok(()) }
    }
    /// The person acts on a connection. Refused during an answer, while another action with the service goes and while the window closes.
    fn begin_action(&self, provider: ProviderId, start: impl FnOnce(&mut ProviderState)) -> Result<(), String> {
        let mut view = self.view.lock().unwrap();
        self.refuse_during_answer(&view)?;
        if !view.settings.has(provider) { return Err(providers::GONE.into()); }
        let card = view.providers.of_mut(provider);
        if card.loading || card.auth_pending { return Err("Подключение уже обновляется".into()); }
        start(card);
        view.clear_error_for_request();
        Ok(())
    }
    /// A short change of a connection: a model or a confirmation. `end_provider` ends it.
    fn begin_provider(&self, provider: ProviderId) -> Result<(), String> {
        self.begin_action(provider, |card| card.loading = true)
    }
    /// The card shows what the change left, an error goes into the red bar.
    fn end_provider(&self, app: &tauri::AppHandle, provider: ProviderId, result: Result<(), Failure>) -> Result<(), String> {
        if let Ok(catalog) = self.clients().catalog_snapshot(provider) { self.apply_catalog(provider, catalog); }
        let result = result.map_err(String::from);
        {
            let mut view = self.view.lock().unwrap();
            view.providers.of_mut(provider).loading = false;
            if let Err(error) = &result { view.error = Some(error.clone()); }
        }
        self.show_links(app);
        result
    }
    /// `change_choice` with the settings of the app. What the window has already seen of a choice that is not saved goes back there too.
    fn save_choice(&self, app: &tauri::AppHandle, change: impl FnOnce(&mut AppState) -> Result<(), String>) -> Result<Settings, String> {
        let saved = change_choice(&self.settings_lock, &self.view, change, || self.persist_unlocked());
        if saved.is_err() { self.emit(app); }
        saved
    }
    /// The same for the service that answers and its model: refused during an answer. An error shown before has been read.
    fn save_answer_choice(&self, app: &tauri::AppHandle, put: impl FnOnce(&mut AppState) -> Result<(), String>) -> Result<Settings, String> {
        self.save_choice(app, |view| {
            self.refuse_during_answer(view)?;
            view.clear_error_for_request();
            put(view)
        })
    }
    /// A choice was made and saved. `before`: the settings as they were. A service that was left is asked no more, and
    /// its phrases go to the new one. The caller shows the links and wakes the loops.
    fn take_choice(&self, before: &Settings) {
        let now = self.view.lock().unwrap().settings.clone();
        self.turns.leave(before, &now);
        let mut session = self.session.lock().unwrap();
        lift_stops(&mut session, before, &now);
        self.sync_room(&session);
    }
    /// The journal line of a choice of `provider`, or of nobody.
    fn journal_choice(&self, provider: Option<ProviderId>) {
        let details = choice_details(&self.view.lock().unwrap(), provider);
        journal::write(journal::Part::Connection, "выбор", &details);
    }
    /// Another model of `provider` for answers: `put` writes it into the settings, then the client takes it.
    /// What the client refuses goes back.
    async fn change_model(&self, app: &tauri::AppHandle, provider: ProviderId, model: &str,
        put: impl FnOnce(&mut AppState) -> Result<(), String>) -> Result<(), String> {
        self.begin_provider(provider)?;
        self.emit(app);
        let _turn = self.hold_service(provider).await;
        // An answer of another service may have begun during the wait, so the choice asks about it again.
        let result = match self.save_answer_choice(app, put) {
            Err(refusal) => Err(Failure::refused(refusal)),
            Ok(before) => match self.clients().select_model(provider, model).await {
                Ok(_) => {
                    self.take_choice(&before);
                    self.journal_choice(Some(provider));
                    Ok(())
                }
                Err(failure) => {
                    // The refusal is what the person has to read, even if the file could not take the old choice back.
                    let _ = self.save_choice(app, |view| { undo_choice(&mut view.settings, &before, provider); Ok(()) });
                    Err(failure)
                }
            },
        };
        self.end_provider(app, provider, result)
    }
    fn apply_catalog(&self, provider: ProviderId, catalog: Catalog) {
        show_catalog(self.view.lock().unwrap().providers.of_mut(provider), catalog);
    }
    fn phase(&self, provider: ProviderId) -> Phase {
        let mut view = self.view.lock().unwrap();
        let card = view.providers.of_mut(provider);
        self.links.lock().unwrap().of(provider).phase(provider, card)
    }
    /// Puts the phases and their reasons into the window, tells translation whether its service takes requests now
    /// and lets the background checks see when the next one is due. Locks the session, the view and the links.
    fn show_links(&self, app: &tauri::AppHandle) {
        // All three to the end: an older look at a service never replaces a newer one.
        let may_go = {
            let mut session = self.session.lock().unwrap();
            let mut view = self.view.lock().unwrap();
            apply_links(&mut session, &mut view, &mut self.links.lock().unwrap())
        };
        self.emit(app);
        if may_go { self.turns.wake(); }
        self.turns.wake_checks();
    }
    /// Runs a started check under a turn already taken: catalog, `check_done`, card.
    async fn run_check(&self, app: &tauri::AppHandle, provider: ProviderId, check: Check) -> Result<(), Failure> {
        let started = Instant::now();
        let result = self.clients().refresh_models(provider, check.by_hand, check.cancel.clone()).await.map(drop);
        let took = started.elapsed();
        // A check that failed may have changed the client too: a login that is gone takes the models with it.
        if let Ok(catalog) = self.clients().settled_catalog(provider).await { self.apply_catalog(provider, catalog); }
        let news = self.links.lock().unwrap().of(provider).check_done(&check, result.as_ref().map(|_| ()), Instant::now());
        if news { journal::write(journal::Part::Connection, "проверка", &outcome_details(provider, Some(took), result.as_ref().map(|_| ()))); }
        self.show_links(app);
        result
    }
    /// A request to `provider` ended: the card takes what it changed in the connection, the link how it ended.
    /// Waits for the client, so only who holds the gate asks: another request would keep the client for its whole time.
    async fn request_done(&self, provider: ProviderId, result: Result<(), &Failure>) {
        if let Ok(catalog) = self.clients().settled_catalog(provider).await { self.apply_catalog(provider, catalog); }
        self.links.lock().unwrap().of(provider).request_done(result, Instant::now());
    }
    /// A change of connection takes the service: a check in the background gives way and goes again later.
    async fn hold_service(&self, provider: ProviderId) -> Hold {
        self.links.lock().unwrap().of(provider).cancel_check();
        self.turns.hold(provider).await
    }
    /// Another program of a service: nothing is known of its connection until the check in the background.
    async fn change_program(&self, provider: ProviderId, path: String) -> Result<(), Failure> {
        let _turn = self.hold_service(provider).await;
        self.clients().configure_cli(provider, PathBuf::from(path)).await?;
        *self.view.lock().unwrap().providers.of_mut(provider) = ProviderState::default();
        self.links.lock().unwrap().of(provider).start_over(Some(Instant::now()));
        Ok(())
    }
    fn begin_login(&self, provider: ProviderId) -> Result<Arc<AtomicBool>, String> {
        self.begin_action(provider, |card| card.auth_pending = true)?;
        let cancel = Arc::new(AtomicBool::new(self.closes()));
        self.login_cancel.lock().unwrap().insert(provider, cancel.clone());
        Ok(cancel)
    }
    /// A sign-in that is done makes everything known about the service old. One that is cancelled or failed leaves
    /// the login that was there, and the check in the background finds out what is true.
    fn finish_login(&self, app: &tauri::AppHandle, provider: ProviderId, cancel: &Arc<AtomicBool>, turn: Hold, result: Result<(), Failure>) {
        journal::write(journal::Part::Connection, "вход", &outcome_details(provider, None, result.as_ref().map(|_| ())));
        { let mut logins = self.login_cancel.lock().unwrap();
          if logins.get(&provider).is_some_and(|active| Arc::ptr_eq(active, cancel)) { logins.remove(&provider); } }
        if let Ok(catalog) = self.clients().catalog_snapshot(provider) { self.apply_catalog(provider, catalog); }
        // Whoever signs in while nobody answers wants this service, unless it only translates. A change of the room at this
        // moment does not matter.
        if result.is_ok() {
            match choose_after_login(&self.settings_lock, &self.view, provider, || self.persist_unlocked()) {
                Ok(Some(before)) => { self.take_choice(&before); self.journal_choice(Some(provider)); }
                Ok(None) => {}
                Err(error) => self.view.lock().unwrap().error = Some(error),
            }
        }
        {
            let mut view = self.view.lock().unwrap();
            let card = view.providers.of_mut(provider);
            card.auth_pending = false;
            let something_to_check = provider != ProviderId::Chatgpt || card.connected;
            let mut links = self.links.lock().unwrap();
            let link = links.of(provider);
            match result {
                Ok(()) => link.start_over(Some(Instant::now())),
                Err(failure) => {
                    if something_to_check { link.check_now(Instant::now()); }
                    if failure.kind != FailureKind::Cancelled { view.error = Some(failure.told()); }
                }
            }
        }
        // The service goes back before the check is called: it would find the service taken and come a second later.
        drop(turn);
        self.show_links(app);
    }
    /// Starts recognition in the background. Asked while it starts, it starts once more right after.
    fn prepare_audio(self: &Arc<Self>, app: tauri::AppHandle) {
        let mut workers = self.audio_init_threads.lock().unwrap();
        if self.closing.load(Ordering::Acquire) || !self.starts.begin() { return; }
        workers.retain(|worker| !worker.is_finished());
        let generation = self.audio_generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.view.lock().unwrap().recognition_starts();
        self.emit(&app);
        let this = self.clone();
        let worker = std::thread::spawn(move || {
            // Two workers at once would take the memory twice. Closing one waits for its process: it leaves the lock first.
            let before = this.transcriber.lock().unwrap().take();
            drop(before);
            // Nobody holds the files of Turbo now.
            this.turbo.remove_if_asked();
            let prepared = (|| -> Result<(Transcriber, transcription::WarmupResult), StartFailure> {
                let devices = audio::enumerate_devices().map_err(|raw| StartFailure { cause: recognition::Cause::NoDevices, raw })?;
                // The saved choice stays empty while the user has not picked a device: an
                // empty choice follows the system, a stored one would freeze it.
                this.view.lock().unwrap().devices = devices.into();
                this.emit(&app);
                this.launch_whisper(false)
            })();
            match &prepared {
                Ok((engine, warmup)) => journal::write(journal::Part::Whisper, "готов", &[
                    ("модель", warmup.model.clone()),
                    ("устройство", if engine.on_graphics_card() { "видеокарта" } else { "процессор" }.to_string()),
                    ("загрузка", format!("{:.2}с", warmup.load_seconds)),
                    ("прогрев", format!("{:.2}с", warmup.warmup_seconds)),
                ]),
                Err(failure) => journal::write(journal::Part::Whisper, "не запустился",
                    &[("причина", failure.cause.code().to_owned()), (journal::RAW, failure.raw.clone())]),
            }
            if generation != this.audio_generation.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire) { this.starts.end(); return; }
            let works = prepared.is_ok();
            match prepared {
                Ok((engine, warmup)) => {
                    *this.transcriber.lock().unwrap() = Some(Arc::new(engine));
                    this.view.lock().unwrap().recognition_ready(recognition::name_of(&warmup.model));
                }
                Err(failure) => {
                    let card = this.start_failure_card(&failure);
                    // Where the model is to be chosen, Turbo stands beside the usual one, if the graphics card is for it.
                    if card.offers_download(true) { this.ask_about_the_card(); }
                    this.view.lock().unwrap().recognition_failed(card);
                }
            }
            // The next start says for itself what it does: this outcome would only flash.
            if this.starts.end() { this.prepare_audio(app.clone()); } else { this.emit(&app); }
            if !works { return; }
            this.ask_about_the_card();
            this.emit(&app);
            if this.turbo.leaves_the_queue() { this.install_turbo(&app); }
        });
        workers.push(worker);
    }
    /// Turbo is for a computer with a graphics card that fits. The driver is asked until it answers.
    fn ask_about_the_card(&self) {
        let tools = graphics_card::Tools::of(&self.places);
        if !tools.python.is_file() || !self.turbo.begin_card_question() { return; }
        self.turbo.card_is(graphics_card::ask(&tools, &|| self.closes()));
    }
    /// Turbo should run and does not, or it runs and should not: recognition starts anew. A talk comes first, and its end
    /// does the same.
    fn follow_turbo(self: &Arc<Self>, app: tauri::AppHandle) {
        match self.turbo.needs_a_restart().then(|| self.view.lock().unwrap().recognition_may_restart()) {
            Some(true) => return self.prepare_audio(app),
            Some(false) => {}
            // Turbo does not run, so nobody holds its files.
            None => self.turbo.remove_if_asked(),
        }
        self.emit(&app);
    }
    /// Brings the usual model, and recognition starts by itself. `fresh`: a torn one is taken away first.
    fn install_usual(self: &Arc<Self>, app: &tauri::AppHandle, fresh: bool) {
        let Some(download) = self.usual_download() else { return; };
        let Some(before) = self.view.lock().unwrap().recognition.clone().filter(|card| card.offers_download(fresh)) else { return; };
        let Some(cancel) = self.downloads.begin() else { return; };
        // One download at a time, and without this one there is no recognition.
        self.turbo_downloads.cancel();
        let (this, app) = (self.clone(), app.clone());
        let total = download.model.total();
        this.show_recognition(&app, model_download::card_of(&model_download::Step::Loaded { saved: download.saved() }, total));
        tauri::async_runtime::spawn(async move {
            // One that does not go now is replaced at the end of the download.
            if fresh { let _ = download.remove(); }
            let result = download.run(cancel, |step| this.show_recognition(&app, model_download::card_of(&step, total))).await;
            this.downloads.end();
            this.show_recognition(&app, model_download::after(&result, download.saved(), total, &before));
            if result.is_ok() { this.prepare_audio(app); }
        });
    }
    /// Brings what Turbo lacks. Recognition works meanwhile.
    fn install_turbo(self: &Arc<Self>, app: &tauri::AppHandle) {
        let Some(install) = self.turbo_installation() else { return; };
        let Some(cancel) = self.turbo_downloads.begin() else { return; };
        self.turbo.begin_install();
        let (this, app) = (self.clone(), app.clone());
        tauri::async_runtime::spawn(async move {
            let end = install.run(cancel, |step| { this.turbo.step(step); this.emit(&app); }).await;
            this.turbo_downloads.end();
            this.turbo.ended(end);
            this.follow_turbo(app);
        });
    }
    /// None in Linux.
    fn turbo_installation(self: &Arc<Self>) -> Option<turbo_install::Install> {
        let files = self.turbo.files()?.clone();
        let (unpacks, checks) = (self.clone(), self.clone());
        Some(turbo_install::Install {
            archive: download(files.whisper.clone(), files.archive.clone()), model: download(files.models(), files.model.clone()), way: self.turbo.way(),
            unpack: Arc::new(move |archive, folder| graphics_card::unpack(&graphics_card::Tools::of(&unpacks.places), archive, folder, &|| unpacks.closes())),
            check: Arc::new(move || checks.check_card()),
            files,
        })
    }
    /// Has the card read a phrase with the usual model, in a process beside the one that works. Ok: the way in which it did.
    fn check_card(&self) -> Result<String, StartFailure> {
        let graphics = self.turbo.files().map(|files| turbo::Graphics::of(files, None));
        let (_, warmup) = self.launch(graphics.as_ref(), recognition::OWN_MODEL)?;
        warmup.way.ok_or_else(|| StartFailure { cause: recognition::Cause::Other, raw: "Whisper не назвал способ вычислений".into() })
    }
    /// What the window says about a start that failed.
    fn start_failure_card(&self, failure: &StartFailure) -> recognition::Card {
        let (saved, total) = self.usual_download().map_or((0, 0), |download| (download.saved(), download.model.total()));
        recognition::card(failure, &recognition::Facts { linux: cfg!(target_os = "linux"), by_hand: self.by_hand, saved, total })
    }
    /// None in Linux, where a command brings the model.
    fn usual_download(&self) -> Option<model_download::Download> { Some(download(self.places.models.clone()?, model_download::small())) }
    /// Recognition does not work, and nothing is under way that would start it.
    fn recognition_rests(&self) -> bool {
        !self.view.lock().unwrap().audio_ready && !self.starts.running() && !self.downloads.running()
    }
    fn show_recognition(&self, app: &tauri::AppHandle, card: recognition::Card) {
        self.view.lock().unwrap().recognition = Some(card);
        self.emit(app);
    }
    /// Ctrl+Alt+S: a picture of the screen goes into the open room, then the window comes forward.
    fn take_screenshot(&self, app: &tauri::AppHandle) {
        if self.screenshot_busy.swap(true, Ordering::AcqRel) { return; }
        let taken = Instant::now();
        let result = (|| -> Result<(), String> {
            if self.session.lock().unwrap().room.is_none() {
                return Err("Чтобы сохранить снимок экрана, открой комнату или создай новую: Ctrl+Alt+N".into());
            }
            let png = screenshot::take()?;
            let mut session = self.session.lock().unwrap();
            if self.closing.load(Ordering::Acquire) { return Ok(()); }
            let saved = session.add_screenshot(&png, taken);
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
    /// Starts Whisper, as `prepare_audio` did: the worker and what its warm-up said. With Turbo it starts on the graphics
    /// card, and without the card when the card lets it down. `in_a_talk`: see `Turbo::start`.
    fn launch_whisper(&self, in_a_talk: bool) -> Result<(Transcriber, transcription::WarmupResult), StartFailure> {
        self.turbo.start(in_a_talk, |graphics, model| self.launch(graphics, model))
    }
    /// Starts one worker and warms it up.
    fn launch(&self, graphics: Option<&turbo::Graphics>, model: &str) -> Result<(Transcriber, transcription::WarmupResult), StartFailure> {
        let recognition::Places { python, cache, worker, models, .. } = &self.places;
        let mut engine = Transcriber::new(&transcription::Start { python, cache: cache.as_deref(), worker, graphics, models: models.as_deref(), model })?;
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
    /// A talk or an answer goes on: the app must not close by itself.
    fn occupied(&self) -> bool { let view = self.view.lock().unwrap(); view.listening || view.busy }
    /// "Перезапустить и обновить": the window closes as by its cross, and the installer opens the app again.
    fn restart_to_update(self: &Arc<Self>, app: &tauri::AppHandle) {
        let (this, app) = (self.clone(), app.clone());
        tauri::async_runtime::spawn_blocking(move || {
            // Its file is read before the window closes: without it the app would be gone, and nothing would open it again.
            if this.updates.whole_installer().is_none() { return this.emit(&app); }
            let Some(window) = app.get_webview_window("main").filter(|_| !this.occupied()) else { return; };
            this.reopens.store(true, Ordering::Release);
            let _ = window.close();
        });
    }
    /// The last thing the app does: everything is saved, and Whisper is gone.
    #[cfg(windows)]
    fn install_update(&self) {
        let waits = || !self.closed_by_person.load(Ordering::Acquire) || update::windows_ends();
        let Some(installer) = self.updates.installer(waits) else { return; };
        let started = std::env::current_exe().and_then(|program| update::installation(&installer, &program, self.reopens.load(Ordering::Acquire)).spawn());
        let outcome = started.map_or_else(|error| error.to_string(), |_| "да".into());
        journal::write(journal::Part::App, "установка обновления", &[("началась", outcome)]);
    }
    fn shutdown(&self) {
        self.closing.store(true, Ordering::Release);
        self.save_answer_place();
        self.updates.stop();
        self.downloads.cancel();
        self.turbo_downloads.cancel();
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

/// A download as the app does it, into this folder.
fn download(folder: PathBuf, model: model_download::Model) -> model_download::Download {
    model_download::Download { folder, model, client: Box::new(system_network::client), free_space: system_network::free_space,
        timing: model_download::Timing::default(), also: 0, part: journal::Part::Whisper, what: "модель" }
}

/// The worker of `Backend` for `listening::Decoder`.
struct LiveWhisper { this: Arc<Backend>, app: tauri::AppHandle }

/// Why Whisper does not start while the window closes.
const CLOSING_APP: &str = "Приложение закрывается";
const CLOSING_WINDOW: &str = "Окно закрывается";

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
    /// `audio_ready` stays true and `starts` untouched: otherwise a button of recognition would start a second Whisper.
    fn restart(&mut self) -> Result<(), String> {
        let this = &self.this;
        if this.closes() { return Err(CLOSING_APP.into()); }
        this.change_issues(&self.app, |issues| issues.whisper = true);
        // Closing a worker waits for its process to end: it leaves the lock first.
        let broken = this.transcriber.lock().unwrap().take();
        // When it was Turbo, the talk goes on without the graphics card.
        if let Some(broken) = &broken { this.turbo.let_down(broken.failure().as_ref()); }
        drop(broken);
        let (engine, warmup) = this.launch_whisper(true).map_err(|failure| format!("{}: {}", failure.cause.code(), failure.raw))?;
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

/// Puts the settings on the disk. The connections go first: the settings may name one of them.
fn write_settings(file: &Path, connections: &Store, settings: &Settings) -> Result<(), String> {
    let bytes = settings.to_file().map_err(|_| "Не удалось подготовить настройки")?;
    connections.save(&settings.connections)?;
    let temp = file.with_extension("tmp");
    fs::write(&temp, bytes).map_err(|_| "Не удалось сохранить настройки")?;
    fs::rename(temp, file).map_err(|_| "Не удалось заменить файл настроек".to_string())
}

/// The card of a service as its client knows the connection now. A sign-in or a short change that owns the card goes on.
fn show_catalog(state: &mut ProviderState, catalog: Catalog) {
    state.models = catalog.models.into_iter().map(UiModel::from).collect();
    state.selected_model = catalog.selected;
    state.connected = catalog.connected;
    state.budget_confirmed = catalog.budget_confirmed;
    state.extra_usage = catalog.extra_usage;
    state.overage_seen = catalog.overage_seen;
    state.note = catalog.note;
    state.registered = catalog.registered;
    state.app_name = catalog.app_name;
    state.account = catalog.account;
}

/// The state of a service and the line under it: why it is so, or what the client has to say about the login.
fn state_of(link: &Link, provider: ProviderId, card: &ProviderState) -> (Phase, String) {
    let phase = link.phase(provider, card);
    let note = || card.note.clone().unwrap_or_default();
    let line = match phase {
        Phase::ExtraUsage => providers::paid_use_text(card.overage_seen).into(),
        Phase::Unavailable | Phase::SignedOut | Phase::Missing | Phase::Unsuitable => link.reason().unwrap_or_else(note),
        Phase::Working | Phase::Checking | Phase::Limits | Phase::Model => note(),
        Phase::Auth => String::new(),
    };
    (phase, line)
}

/// Puts the phases and their reasons on the cards and tells translation whether its service takes requests now.
/// True: what waited for a service may go, so the loops of translation and background compression are to be woken.
fn apply_links(session: &mut RoomSession, view: &mut AppState, links: &mut Links) -> bool {
    let (answers, translates) = (chosen_service(&view.settings), translating_service(&view.settings));
    session.translator.set_apart(translates != answers);
    let mut may_go = false;
    for provider in view.settings.services() {
        let (card, link) = (view.providers.of_mut(provider), links.of(provider));
        let before = card.phase;
        (card.phase, card.status) = state_of(link, provider, card);
        // Background compression waits for the one that answers.
        may_go |= answers == Some(provider) && card.phase == Phase::Working && before != Phase::Working;
        if translates != Some(provider) { continue; }
        let own_model = translation_model(&view.settings, provider).is_some();
        let wait = link.wait(&view.settings.title_of(provider), provider, card.phase, own_model);
        may_go |= wait.is_none() && (session.translator.waits_for_service() || card.phase != before);
        session.translator.service_waits(wait);
    }
    // Nobody translates: a phrase said now is missed and waits for «Перевести» of the service chosen later.
    if translates.is_none() { session.translator.service_waits(Some(Wait { text: None, keep_queue: false })); }
    view.translation = session.translation_view();
    may_go
}

/// What the journal says about a failure: the code of the service, if it gave one, and our own words. The words of the service
/// itself may name an account, so they do not go there.
fn failure_details(failure: &Failure) -> Vec<(&'static str, String)> {
    let code = failure.code.iter().map(|code| ("код", code.clone()));
    code.chain([("ошибка", failure.text.clone())]).collect()
}

/// What the journal says about a connection by a key. An address of one's own and the name stay out of it.
fn connection_details(known: &providers::api::Connection) -> [(&'static str, String); 3] {
    [("сервис", ProviderId::Api(known.id).code()), ("вид", known.service.clone()), ("формат", known.format.title().into())]
}

/// How a check, a sign-in, a renewal or a signing out ended, for the journal.
fn outcome_details(provider: ProviderId, took: Option<Duration>, result: Result<(), &Failure>) -> Vec<(&'static str, String)> {
    [vec![("сервис", provider.code())], outcome(took, result)].concat()
}
fn outcome(took: Option<Duration>, result: Result<(), &Failure>) -> Vec<(&'static str, String)> {
    let failure = result.err();
    let cancelled = failure.is_some_and(|failure| failure.kind == FailureKind::Cancelled);
    let outcome = if cancelled { "отменён" } else if failure.is_some() { "ошибка" } else { "готов" };
    let mut details = vec![("исход", outcome.to_string())];
    details.extend(took.map(|took| ("длительность", journal::seconds(took))));
    details.extend(failure.filter(|_| !cancelled).map(failure_details).unwrap_or_default());
    details
}

/// Who answers, sums up and compresses. None: nobody.
fn chosen_service(settings: &Settings) -> Option<ProviderId> {
    settings.last_service().filter(|_| !settings.only_transcription)
}

/// Who translates speech: the one that answers until another one is chosen for it. None: nobody.
fn translating_service(settings: &Settings) -> Option<ProviderId> {
    if settings.translation_provider.is_none() { chosen_service(settings) } else { settings.own_translator() }
}

/// Says in the rows of the linked chats how much of each goes with the next answer.
fn show_chat_rooms(view: &mut AppState) {
    let Some(provider) = chosen_service(&view.settings) else { return };
    // Only the list of models tells the window of the chosen one.
    let card = view.providers.of(provider);
    if !card.models.iter().any(|model| Some(&model.id) == card.selected_model.as_ref()) { return; }
    let share = chats_share(&view.room_prep, view.history_total, budget_of(card, 0));
    let sizes: Vec<usize> = view.linked_chats.iter().map(|chat| chat.bytes).collect();
    for (chat, room) in view.linked_chats.iter_mut().zip(chats::section::rooms(&sizes, share)) { chat.room = Some(room); }
}

/// How long a request to the chosen model may be, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Budget {
    /// The whole request, by what is known of the tokens of its text.
    whole: usize,
    /// What the linked chats take their share of: a byte for a token, so a better count does not double every request with a chat.
    /// Never more than a whole request without pictures.
    chats: usize,
}

/// The budget of a request with `pictures` to the model chosen on the card.
fn budget_of(card: &ProviderState, pictures: usize) -> Budget {
    let window = card.model().and_then(|model| model.context_window);
    let density = card.density.as_ref().filter(|density| Some(&density.model) == card.selected_model.as_ref()).map(|density| density.bytes);
    let whole = |pictures| providers::request_budget(window, density, pictures);
    Budget { whole: whole(pictures), chats: providers::input_budget(window).min(whole(0)) }
}

/// What the service told about the tokens of a request of `bytes` bytes counts the next requests to the same model.
fn learn_density(card: &mut ProviderState, model: Option<&str>, bytes: usize, usage: &serde_json::Value) {
    let (Some(model), Some(density)) = (model, providers::measured_density(bytes, usage)) else { return };
    if card.density.as_ref().is_some_and(|known| known.refused && known.model == model) { return; }
    card.density = Some(providers::Density { model: model.into(), bytes: density, refused: false });
}

/// The service refused a request to `model` as too long, one of up to `limit` bytes with `pictures`. Until another
/// model answers or the app is closed, a token is a byte for this one. When that makes a request no shorter, the window
/// is smaller than the service told, and a token takes even less. True: a request is now shorter than the refused one,
/// so it is worth asking again.
fn shorten_requests(card: &mut ProviderState, model: Option<&str>, pictures: usize, limit: usize) -> bool {
    let Some(model) = model else { return false };
    let refused = |bytes| Some(providers::Density { model: model.into(), bytes, refused: true });
    // A refusal that comes late, to a longer request, does not make the next ones longer again.
    let known = card.density.as_ref().filter(|density| density.refused && density.model == model).map_or(1.0, |density| density.bytes);
    for bytes in [1.0, 0.5, 0.25].into_iter().filter(|bytes| *bytes <= known) {
        card.density = refused(bytes);
        if budget_of(card, pictures).whole < limit { return true; }
    }
    card.density = refused(known);
    false
}

/// The part of `budget` that the linked chats may take in a room with this preparation and this many entries.
fn chats_share(prep: &RoomPrep, entries: usize, budget: Budget) -> usize {
    chats::section::share(compaction::free_space(prep, entries, budget.chats))
}

/// What the linked chats of `room` add to an answer within `budget`, and what they leave of it for the rest.
fn room_for_chats(chats: &Chats, room: &rooms::Room, budget: Budget) -> (String, usize) {
    let section = chats.section(&room.linked_chats, chats_share(&room.prep, room.entries.len(), budget));
    let left = budget.whole.saturating_sub(section.len());
    (section, left)
}

/// What an answer sends: the linked chats, then the room.
#[derive(Debug, PartialEq, Eq)]
struct AnswerRequest {
    linked: String,
    prompt: String,
    /// The linked chats gave way to the conversation: less of them goes than their rows promise.
    chats_gave_way: bool,
    /// The first and the last entry that the model does not see whole.
    missing: Option<(usize, usize)>,
    /// Why the button could not compress the conversation.
    failed: Option<Failure>,
}

/// The request of an answer within `budget`. Something always goes: the only refusal is a preparation longer than the model.
/// When the conversation does not fit, the linked chats give way first, up to three quarters of what they usually take,
/// while the first of them still goes.
/// Then, with `may_compress`, the button compresses the conversation: `compress` gets the bytes left for the room and gives
/// its prompt. Without it, or when it fails, the oldest entries stay out. `memory` is the memory of the room as saved now.
async fn answer_request<F: std::future::Future<Output = Result<String, Failure>>>(chats: &Chats, room: &rooms::Room, budget: Budget,
    memory: impl Fn() -> context::MemoryCheckpoint, may_compress: bool, compress: impl FnOnce(usize) -> F) -> Result<AnswerRequest, Failure> {
    let (usual, left) = room_for_chats(chats, room, budget);
    let least = (usual.len() / 4).max(chats::section::LEAST).min(usual.len());
    let checkpoint = memory();
    let whole = |left: usize| context::ready_prompt(&room.entries, &checkpoint, left, false, &room.prep);
    if let Some(prompt) = whole(left) {
        return Ok(AnswerRequest { linked: usual, prompt, chats_gave_way: false, missing: None, failed: None });
    }
    if let Some(prompt) = whole(budget.whole.saturating_sub(least)) {
        // It did not fit beside the usual chats, so what is left for them is less than usual.
        let linked = chats.section(&room.linked_chats, budget.whole - prompt.len());
        return Ok(AnswerRequest { linked, prompt, chats_gave_way: true, missing: None, failed: None });
    }
    let mut failed = None;
    if may_compress {
        match compress(left).await {
            Ok(prompt) => return Ok(AnswerRequest { linked: usual, prompt, chats_gave_way: false, missing: None, failed: None }),
            // Without the compression the answer is worth asking for only while the service may still give one.
            // A part that was too long goes again under a shorter budget, as an answer does.
            Err(failure) if matches!(failure.kind, FailureKind::Unavailable | FailureKind::Refused) && !failure.is_too_long() => failed = Some(failure),
            Err(failure) => return Err(failure),
        }
    }
    let takes = usual.len();
    let linked = if least < takes { chats.section(&room.linked_chats, least) } else { usual };
    let newest = context::newest_prompt(&room.entries, &memory(), budget.whole.saturating_sub(linked.len()), &room.prep)
        .ok_or_else(|| Failure::refused(context::PREP_TOO_LARGE))?;
    Ok(AnswerRequest { chats_gave_way: linked.len() < takes, linked, prompt: newest.prompt, missing: newest.missing, failed })
}

/// What stands under an answer that went without a part of the conversation, with less of the linked chats than usual or
/// without the screenshots. `gave_up`: the button has failed to compress, now or for an answer before, and does not try again
/// by itself. `pictures`: what is said about the screenshots.
fn left_out(entries: &[core::TranscriptEntry], request: &AnswerRequest, gave_up: bool, pictures: Option<&str>) -> Option<String> {
    let mut words = Vec::new();
    if let Some(missing) = request.missing {
        words.push(context::missing_note(entries, missing, &chrono::Local));
        // A summary always compresses, and with it the button may try again.
        if gave_up { words.push("Сжать его не вышло. Чтобы попробовать ещё раз, нажми \"Подвести итог\".".into()); }
    }
    if request.chats_gave_way { words.push("Из привязанных чатов вошло меньше обычного: не хватило места.".into()); }
    words.extend(pictures.map(str::to_owned));
    (!words.is_empty()).then(|| words.join(" "))
}

/// The service for «Получить ответ» and «Подвести итог», or what to say when nobody answers.
fn service_to_ask(settings: &Settings, summary: bool) -> Result<ProviderId, String> {
    let purpose = if summary { "итога" } else { "ответа" };
    chosen_service(settings).ok_or_else(|| format!("Сейчас выбрана только расшифровка. Для {purpose} выбери модель"))
}

/// How requests go to one service. The gate is who talks to it now: an answer, a change of connection, a check in the
/// background or translation. The lane is its background compression, which goes beside the gate.
#[derive(Clone, Default)]
struct Way {
    gate: Arc<tokio::sync::Mutex<()>>,
    lane: Arc<tokio::sync::Mutex<()>>,
    /// Wakes its checks in the background: the time of the next one may have changed.
    check: Arc<tokio::sync::Notify>,
    /// It takes one request at a time, so its compression goes through the gate too: Antigravity, GigaChat, a model at home.
    alone: bool,
}

/// Whose turn it is to talk to a service. A gate is always taken before a lane, and only background compression
/// takes a lane without a gate, so the waits never close in a circle.
#[derive(Clone)]
struct Turns {
    session: Arc<Mutex<RoomSession>>,
    /// The services there are. Locked for a moment, and nothing else under it.
    ways: Arc<Mutex<HashMap<ProviderId, Way>>>,
    /// Wakes the loop of translation.
    translate: Arc<tokio::sync::Notify>,
    /// Wakes the loop of background compression.
    compact: Arc<tokio::sync::Notify>,
}

impl Turns {
    fn new(session: Arc<Mutex<RoomSession>>) -> Self {
        let turns = Self { session, ways: Default::default(),
            translate: Arc::new(tokio::sync::Notify::new()), compact: Arc::new(tokio::sync::Notify::new()) };
        for provider in ProviderId::SUBSCRIPTIONS { turns.add(provider, provider == ProviderId::Antigravity); }
        turns
    }
    /// `provider` is there from now on. `alone`: it takes one request at a time. Added again, it keeps its turns: requests may
    /// be on their way.
    fn add(&self, provider: ProviderId, alone: bool) { self.ways.lock().unwrap().entry(provider).or_default().alone = alone; }
    /// The person has removed it. Its checks in the background end.
    fn remove(&self, provider: ProviderId) {
        let way = self.ways.lock().unwrap().remove(&provider);
        if let Some(way) = way { way.check.notify_one(); }
    }
    fn knows(&self, provider: ProviderId) -> bool { self.ways.lock().unwrap().contains_key(&provider) }
    /// What still comes for a service that is gone gets a way of its own, and holds nobody.
    fn way(&self, provider: ProviderId) -> Way { self.ways.lock().unwrap().get(&provider).cloned().unwrap_or_default() }
    fn alone(&self, provider: ProviderId) -> bool { self.way(provider).alone }
    fn check_wake(&self, provider: ProviderId) -> Arc<tokio::sync::Notify> { self.way(provider).check }
    fn wake_checks(&self) {
        for way in self.ways.lock().unwrap().values() { way.check.notify_one(); }
    }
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
        let way = self.way(provider);
        hold.gate = Some(way.gate.lock_owned().await);
        hold.lane = Some(way.lane.lock_owned().await);
        hold
    }
    /// An answer or a summary: pauses translation for `provider` and waits for the gate. A background compression
    /// goes on beside it; in a service that takes one request at a time it is cancelled.
    async fn hold_for_answer(&self, provider: ProviderId) -> Hold {
        let way = self.way(provider);
        {
            let mut session = self.session.lock().unwrap();
            session.translator.pause(provider);
            if way.alone { session.compactor.cancel(provider); }
        }
        let mut hold = Hold { turns: self.clone(), provider, compaction: false, gate: None, lane: None };
        hold.gate = Some(way.gate.lock_owned().await);
        hold
    }
    /// Another choice was made. A service that translates no more loses its translation request, one that answers no more
    /// its background compression: both stop at once, and nothing is waited for. The phrases come back to the queue.
    /// Called after the choice has changed: see `next_translation`.
    fn leave(&self, before: &Settings, now: &Settings) {
        let left = |role: fn(&Settings) -> Option<ProviderId>| role(before).filter(|left| role(now) != Some(*left));
        let mut session = self.session.lock().unwrap();
        if let Some(provider) = left(translating_service) { session.translator.cancel(provider); }
        if let Some(provider) = left(chosen_service) { session.compactor.cancel(provider); }
    }
    /// The service for one translation request, unless an answer or a change of connection holds it.
    fn try_translation(&self, provider: ProviderId) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        self.way(provider).gate.try_lock_owned().ok()
    }
    /// Translation of `provider` has nothing to send now and gives the service back. Where one request goes at a time,
    /// background compression waits while translation has work, so it may go now. Without this wake it would wait for the next
    /// phrase, which makes translation wait again, and in a translated room it would never go.
    fn translation_idle(&self, provider: ProviderId, gate: tokio::sync::OwnedMutexGuard<()>) {
        drop(gate);
        if self.alone(provider) { self.compact.notify_one(); }
    }
    /// The service for a background compression: its free lane, or its free gate if it takes one request at a time.
    fn try_compaction(&self, provider: ProviderId) -> Option<Lane> {
        let way = self.way(provider);
        let turn = if way.alone { way.gate } else { way.lane };
        Some(Lane { turns: self.clone(), guard: Some(turn.try_lock_owned().ok()?), wake: true })
    }
    /// The service for a check in the background: only when no request uses it. Nothing is cancelled for it.
    fn try_check(&self, provider: ProviderId) -> Option<Quiet> {
        let way = self.way(provider);
        let gate = way.gate.try_lock_owned().ok()?;
        let lane = way.lane.try_lock_owned().ok()?;
        Some(Quiet { turns: self.clone(), gate: Some(gate), lane: Some(lane) })
    }
    /// The next background compression of `provider` and the lane it goes on. None: the lane is taken or there is no job.
    /// `chosen` is asked under the lock of the session, for the same reason as in `next_translation`.
    fn background_job(&self, provider: ProviderId, budget: usize, chosen: impl FnOnce() -> bool) -> Option<(Lane, compaction::Job)> {
        let (alone, lane) = (self.alone(provider), self.try_compaction(provider)?);
        let job = {
            let mut session = self.session.lock().unwrap();
            if chosen() { session.next_compaction(provider, alone, budget) } else { None }
        };
        let Some(job) = job else {
            lane.idle();
            // Where one request goes at a time, the try held the service translation takes too: a phrase that came
            // meanwhile found it taken, and its translation waits for a wake. Only a translation that can send here and now
            // is woken: waking one that cannot would bring both loops back to each other without end.
            let session = self.session.lock().unwrap();
            let ready = alone && session.translator.goes_first() && session.translator.ready(provider);
            drop(session);
            if ready { self.translate.notify_one(); }
            return None;
        };
        Some((lane, job))
    }
    /// The answer button compresses the history itself: no background compression begins meanwhile, and it waits for the
    /// one on its way. Where one request goes at a time nothing is waited for: the answer holds the gate, and
    /// `hold_for_answer` cancelled the background compression. `stop` ends the wait: the answer was cancelled.
    async fn await_compaction(&self, provider: ProviderId, stop: impl Fn() -> bool) -> Result<ButtonCompaction, Failure> {
        self.session.lock().unwrap().compactor.set_button(true);
        // Made before the wait: a wait that stops or is dropped still lifts the flag.
        let mut button = ButtonCompaction { turns: self.clone(), lane: None };
        let way = self.way(provider);
        if way.alone { return Ok(button); }
        tokio::select! {
            lane = way.lane.lock_owned() => {
                button.lane = Some(lane);
                Ok(button)
            }
            _ = until(stop) => Err(Failure::cancelled()),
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

/// A check in the background owns the gate and the lane while this lives. Going, it wakes both loops:
/// a phrase or a part of the history that came meanwhile found the service taken.
struct Quiet { turns: Turns, gate: Option<tokio::sync::OwnedMutexGuard<()>>, lane: Option<tokio::sync::OwnedMutexGuard<()>> }

impl Drop for Quiet {
    fn drop(&mut self) {
        self.lane.take();
        self.gate.take();
        self.turns.wake();
    }
}

/// Waits until `stop` says so.
async fn until(stop: impl Fn() -> bool) {
    while !stop() { tokio::time::sleep(Duration::from_millis(25)).await; }
}

/// The turn of an answer and the phase of its service. The pauses start anew. A check of a working service is cancelled.
/// For a silent service the answer waits for the check on its way, or runs `check` under its own turn. `stop` ends either wait.
async fn turn_for_answer<F: std::future::Future<Output = ()>>(turns: &Turns, links: &Mutex<Links>, provider: ProviderId,
    phase: impl Fn() -> Phase, check: impl FnOnce() -> F, stop: impl Fn() -> bool) -> Result<(Hold, Phase), Failure> {
    let works = phase() == Phase::Working;
    let checks_then = {
        let mut links = links.lock().unwrap();
        let link = links.of(provider);
        if works { link.cancel_check(); }
        link.tried_by_hand(Instant::now());
        link.checks()
    };
    let hold = tokio::select! {
        hold = turns.hold_for_answer(provider) => hold,
        _ = until(&stop) => return Err(Failure::cancelled()),
    };
    // A check that ended while the answer waited is the newest word on the service: no second one goes after it.
    if phase() != Phase::Working && links.lock().unwrap().of(provider).checks() == checks_then {
        let own = check();
        tokio::pin!(own);
        tokio::select! {
            // The check first: it must have begun before it can be cancelled.
            biased;
            _ = &mut own => {}
            _ = until(&stop) => {
                links.lock().unwrap().of(provider).cancel_check();
                own.await;
            }
        }
        if stop() { return Err(Failure::cancelled()); }
    }
    Ok((hold, phase()))
}

/// The longest sleep of the background checks. A computer that slept itself would otherwise finish a long pause after it woke.
const CHECK_NAP: Duration = Duration::from_secs(60);
/// How soon a check tries again when its service is taken.
const CHECK_RETRY: Duration = Duration::from_secs(1);

/// The login of ChatGPT is to be renewed now, ahead of its end: only while ChatGPT answers or translates.
fn renewal_due(view: &AppState, renewal_in: Option<Duration>) -> bool {
    let has_work = [chosen_service(&view.settings), translating_service(&view.settings)].contains(&Some(ProviderId::Chatgpt));
    has_work && renewal_in.is_some_and(|left| left.is_zero())
}

/// Checks in the background go while a service is chosen to answer, or while the list or the window shows the services.
/// Otherwise only the one that translates needs them: no program of another is started, and no other is asked.
fn checks_allowed(settings: &Settings, provider: ProviderId, shown: bool) -> bool {
    shown || chosen_service(settings).is_some() || translating_service(settings) == Some(provider)
}

/// How long the checks of a service sleep. Zero: one is to go now.
fn check_nap(due: Option<Instant>, allowed: bool, now: Instant) -> Duration {
    due.filter(|_| allowed).map_or(CHECK_NAP, |due| due.saturating_duration_since(now).min(CHECK_NAP))
}

/// Checks a service in the background when its link says so: at the start, after a pause, when the services are shown.
/// A check goes only while nobody uses the service and gives way to everyone. Its failure shows only on the card.
/// The checks end with the app or when the person removes the service.
fn spawn_checks(this: Arc<Backend>, app: tauri::AppHandle, provider: ProviderId) {
    let wake = this.turns.check_wake(provider);
    tauri::async_runtime::spawn(async move {
        while !this.closing.load(Ordering::Acquire) && this.turns.knows(provider) {
            if provider == ProviderId::Chatgpt && renewal_due(&this.view.lock().unwrap(), this.clients().chatgpt_renewal_in()) {
                this.links.lock().unwrap().of(provider).login_ends(Instant::now());
            }
            let allowed = checks_allowed(&this.view.lock().unwrap().settings, provider, this.services_shown.load(Ordering::Acquire));
            let nap = check_nap(this.links.lock().unwrap().of(provider).due(), allowed, Instant::now());
            if !nap.is_zero() {
                let _ = tokio::time::timeout(nap, wake.notified()).await;
                continue;
            }
            let Some(turn) = this.turns.try_check(provider) else {
                tokio::time::sleep(CHECK_RETRY).await;
                continue;
            };
            let check = {
                let mut links = this.links.lock().unwrap();
                let link = links.of(provider);
                // It may have been called off since: the person signed out or another check was made.
                link.due().is_some_and(|due| due <= Instant::now()).then(|| link.check_started(false))
            };
            if let Some(check) = check { let _ = this.run_check(&app, provider, check).await; }
            drop(turn);
        }
    });
}

/// A background compression owns the lane of its service while this lives, or the gate of one that takes a request at a time.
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

/// The saved model of `provider` for answers. None: the one its client picks from the list.
fn answer_model(settings: &Settings, provider: ProviderId) -> Option<String> {
    match provider {
        ProviderId::Chatgpt => settings.chatgpt_model.clone(),
        ProviderId::Antigravity => settings.antigravity_model.clone(),
        ProviderId::Claude => settings.claude_model.clone(),
        ProviderId::Api(_) => settings.connection(provider)?.model.clone(),
    }
}

/// None: the connection is gone.
fn answer_model_slot(settings: &mut Settings, provider: ProviderId) -> Option<&mut Option<String>> {
    Some(match provider {
        ProviderId::Chatgpt => &mut settings.chatgpt_model,
        ProviderId::Antigravity => &mut settings.antigravity_model,
        ProviderId::Claude => &mut settings.claude_model,
        ProviderId::Api(_) => &mut settings.connection_mut(provider)?.model,
    })
}

/// The model that translates for `provider`. None: its model for answers.
fn translation_model(settings: &Settings, provider: ProviderId) -> Option<String> {
    match provider {
        ProviderId::Chatgpt => settings.chatgpt_translation_model.clone(),
        ProviderId::Antigravity => settings.antigravity_translation_model.clone(),
        ProviderId::Claude => settings.claude_translation_model.clone(),
        ProviderId::Api(_) => settings.connection(provider)?.translation_model.clone(),
    }
}

/// None: the connection is gone.
fn translation_model_slot(settings: &mut Settings, provider: ProviderId) -> Option<&mut Option<String>> {
    Some(match provider {
        ProviderId::Chatgpt => &mut settings.chatgpt_translation_model,
        ProviderId::Antigravity => &mut settings.antigravity_translation_model,
        ProviderId::Claude => &mut settings.claude_translation_model,
        ProviderId::Api(_) => &mut settings.connection_mut(provider)?.translation_model,
    })
}

/// Who answers, who translates, the six models, for answers and for translation, and the connections with theirs have
/// commands of their own: they always come from `current`.
fn keep_choice(new: &mut Settings, current: &Settings) {
    new.provider = current.provider.clone();
    new.only_transcription = current.only_transcription;
    new.translation_provider = current.translation_provider.clone();
    new.chatgpt_model = current.chatgpt_model.clone();
    new.antigravity_model = current.antigravity_model.clone();
    new.claude_model = current.claude_model.clone();
    new.chatgpt_translation_model = current.chatgpt_translation_model.clone();
    new.antigravity_translation_model = current.antigravity_translation_model.clone();
    new.claude_translation_model = current.claude_translation_model.clone();
    new.connections = current.connections.clone();
}

/// The client of `provider` has refused a model that is saved already: the choice becomes what it was `before`. Connections
/// may have come and gone since, so of them only the model goes back. Who translates is not a part of that choice, and
/// another one may have been chosen since.
fn undo_choice(now: &mut Settings, before: &Settings, provider: ProviderId) {
    let connections = std::mem::take(&mut now.connections);
    let translator = now.translation_provider.take();
    keep_choice(now, before);
    (now.connections, now.translation_provider) = (connections, translator);
    if let Some(slot) = answer_model_slot(now, provider) { *slot = answer_model(before, provider); }
}

/// What changes past the settings form: the look of the windows, the two keys and the window with the answer.
fn keep_windows(new: &mut Settings, current: &Settings) {
    new.hide_from_capture = current.hide_from_capture;
    new.window_opacity = current.window_opacity;
    new.lone_keys = current.lone_keys;
    new.answer_out = current.answer_out;
    new.answer_place = current.answer_place;
}

/// The keys of other programs are heard only while a talk goes on, the person has not switched them off and there is
/// a model to ask. With transcription alone they would bring no answer and only take Alt away from the menus.
#[cfg(any(windows, test))]
fn hears_other_programs(view: &AppState) -> bool {
    view.listening && view.settings.lone_keys && chosen_service(&view.settings).is_some()
}

/// Changes the choice and saves it. `change` refuses before it changes anything. A choice that is not saved goes back,
/// the other settings stay. Returns the settings as they were.
fn change_choice(lock: &Mutex<()>, view: &Mutex<AppState>, change: impl FnOnce(&mut AppState) -> Result<(), String>,
    persist: impl Fn() -> Result<(), String>) -> Result<Settings, String> {
    let _write = lock.lock().unwrap();
    let before = {
        let mut view = view.lock().unwrap();
        let before = view.settings.clone();
        change(&mut view)?;
        before
    };
    if let Err(error) = persist() {
        keep_choice(&mut view.lock().unwrap().settings, &before);
        // Of the two files the first may have taken the new choice.
        let _ = persist();
        return Err(error);
    }
    Ok(before)
}

const BUSY: &str = "Дождись ответа или отмени его";
const NO_SUCH_MODEL: &str = "Модель отсутствует в каталоге. Обнови список моделей.";

fn listed(view: &AppState, provider: ProviderId, model: &str) -> bool {
    view.providers.of(provider).models.iter().any(|listed| listed.id == model)
}

/// `model` becomes the model of `provider` for answers: one from its list or the one saved earlier.
fn put_model(view: &mut AppState, provider: ProviderId, model: &str) -> Result<(), String> {
    if answer_model(&view.settings, provider).as_deref() == Some(model) { return Ok(()); }
    let known = listed(view, provider, model);
    let slot = answer_model_slot(&mut view.settings, provider).ok_or(providers::GONE)?;
    if !known { return Err(NO_SUCH_MODEL.into()); }
    *slot = Some(model.into());
    Ok(())
}

/// The model of `provider` for translation. None: the one that answers.
fn put_translation_model(view: &mut AppState, provider: ProviderId, model: Option<String>) -> Result<(), String> {
    let known = model.as_ref().is_none_or(|model| listed(view, provider, model));
    let slot = translation_model_slot(&mut view.settings, provider).ok_or(providers::GONE)?;
    if !known { return Err(NO_SUCH_MODEL.into()); }
    *slot = model;
    Ok(())
}

/// Who answers from now on, and its model with it. None: nobody, and the last service stays in the settings.
/// Like `put_model`, refuses before it changes anything.
fn put_service(view: &mut AppState, provider: Option<ProviderId>, model: Option<&str>) -> Result<(), String> {
    if let Some(provider) = provider {
        if !view.settings.has(provider) { return Err(providers::GONE.into()); }
        if let Some(model) = model { put_model(view, provider, model)?; }
        view.settings.provider = provider.code();
    }
    view.settings.only_transcription = provider.is_none();
    Ok(())
}

/// Who translates from now on. None: the one that answers, whoever that is.
fn put_translator(view: &mut AppState, provider: Option<ProviderId>) -> Result<(), String> {
    if provider.is_some_and(|provider| !view.settings.has(provider)) { return Err(providers::GONE.into()); }
    view.settings.translation_provider = provider.map(ProviderId::code);
    Ok(())
}

/// A sign-in is done: if nobody was chosen, its service answers from now on, and the settings as they were come back.
/// None: a service answers already, also when it was chosen at this very moment, or this one was chosen to translate and
/// nothing else.
fn choose_after_login(lock: &Mutex<()>, view: &Mutex<AppState>, provider: ProviderId,
    persist: impl Fn() -> Result<(), String>) -> Result<Option<Settings>, String> {
    let mut chosen = false;
    let before = change_choice(lock, view, |view| {
        chosen = chosen_service(&view.settings).is_some() || view.settings.own_translator() == Some(provider);
        if chosen { Err(String::new()) } else { put_service(view, Some(provider), None) }
    }, persist);
    if chosen { Ok(None) } else { before.map(Some) }
}

/// A stop of translation belonged to the service that translates, a stop of background compression to the one that answers.
/// A choice that changes this service or one of its two models lifts the stop. The missed phrases keep waiting for "Перевести".
fn lift_stops(session: &mut RoomSession, before: &Settings, now: &Settings) {
    let changes = |role: fn(&Settings) -> Option<ProviderId>| {
        let in_use = |settings: &Settings| role(settings)
            .map(|provider| (provider, answer_model(settings, provider), translation_model(settings, provider)));
        in_use(before) != in_use(now)
    };
    if changes(translating_service) { session.translator.resume(); }
    if changes(chosen_service) { session.compactor.start_anew(); }
}

/// What the journal says about a choice: the service and its model for answers, saved or picked by its client.
fn choice_details(view: &AppState, provider: Option<ProviderId>) -> Vec<(&'static str, String)> {
    let Some(provider) = provider else { return vec![("сервис", "никто".into())] };
    let model = answer_model(&view.settings, provider).or_else(|| view.providers.of(provider).selected_model.clone());
    vec![("сервис", provider.code()), ("модель", model_name(model.as_deref()))]
}

/// A model as the journal names it. A program at home may call it by its file, and the folders may have the name of the person.
fn model_name(model: Option<&str>) -> String {
    model.and_then(|model| model.rsplit(['/', '\\']).next()).unwrap_or("нет").into()
}

/// The next translation request for `provider`. None also when another choice was made since the loop looked:
/// a request begun after `Turns::leave` would be seen by nobody and would hold the queue to its end.
fn next_translation(session: &mut RoomSession, view: &Mutex<AppState>, provider: ProviderId) -> Option<translation::Batch> {
    if translating_service(&view.lock().unwrap().settings) != Some(provider) { return None; }
    session.next_translation(provider)
}

/// Translates the phrases of the open room in the background: one request at a time, while the service is free.
fn spawn_translation(this: Arc<Backend>, app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            this.turns.translate.notified().await;
            while !this.closing.load(Ordering::Acquire) {
                let (provider, model) = {
                    let view = this.view.lock().unwrap();
                    let Some(provider) = translating_service(&view.settings) else { break };
                    (provider, translation_model(&view.settings, provider))
                };
                // An answer or a change of connection holds the service: its end wakes translation again.
                let Some(gate) = this.turns.try_translation(provider) else { break };
                let batch = {
                    let mut session = this.session.lock().unwrap();
                    let batch = next_translation(&mut session, &this.view, provider);
                    this.sync_room(&session);
                    batch
                };
                this.emit(&app);
                let Some(batch) = batch else { this.turns.translation_idle(provider, gate); break };
                let service = ("сервис", batch.provider.code());
                journal::write(journal::Part::Translation, "начат", &[service.clone()]);
                let started = Instant::now();
                let reply = this.clients().translate(batch.provider, model.as_deref(), translation::INSTRUCTIONS, &batch.prompt, batch.cancel.clone()).await;
                let took = ("длительность", journal::seconds(started.elapsed()));
                match &reply {
                    Ok(_) => journal::write(journal::Part::Translation, "завершён", &[took]),
                    Err(_) if batch.cancel.load(Ordering::Acquire) => journal::write(journal::Part::Translation, "отменён", &[service]),
                    Err(failure) => journal::write(journal::Part::Translation, "не удался", &[vec![took], failure_details(failure)].concat()),
                }
                // A request cancelled for an answer says nothing about the service.
                if reply.is_ok() || !batch.cancel.load(Ordering::Acquire) { this.request_done(batch.provider, reply.as_ref().map(|_| ())).await; }
                drop(gate);
                if this.closing.load(Ordering::Acquire) { return; }
                let outcome = match reply { Ok(reply) => Outcome::Reply(reply), Err(failure) => Outcome::Failed(failure) };
                let finished = {
                    let mut session = this.session.lock().unwrap();
                    let finished = session.finish_translation(&batch, outcome);
                    this.sync_saved_room(&session, finished)
                };
                // After the phrases came back to the queue: a long wait makes them missed.
                this.show_links(&app);
                if let Err(error) = finished { this.fail(&app, error); }
            }
        }
    });
}

/// The service for answers and the budget of its model, if a background compression may use it now: only a service
/// that works. An answer on its way, the room and listening are not its business: the compression goes beside
/// an answer, and `Compactor` knows about listening.
fn compaction_service(view: &AppState) -> Option<(ProviderId, Budget)> {
    let provider = chosen_service(&view.settings)?;
    let card = view.providers.of(provider);
    // A short change of connection would cancel it at once.
    if card.phase != Phase::Working || card.loading { return None; }
    card.selected_model.as_ref()?;
    Some((provider, budget_of(card, 0)))
}

/// Compresses the beginning of a long conversation in the background while listening runs, so «Получить ответ»
/// finds a request that already fits: one job at a time, beside answers and translation, or only while the service is free
/// if it takes one request at a time.
fn spawn_compaction(this: Arc<Backend>, app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            this.turns.compact.notified().await;
            while !this.closing.load(Ordering::Acquire) {
                let Some((provider, budget)) = compaction_service(&this.view.lock().unwrap()) else { break };
                // An answer gives a part of the request to the linked chats, and the history gets the rest.
                let left = this.session.lock().unwrap().room.as_ref().map_or(budget.whole, |room| room_for_chats(&this.chats, room, budget).1);
                let chosen = || chosen_service(&this.view.lock().unwrap().settings) == Some(provider);
                let Some((lane, job)) = this.turns.background_job(provider, left, chosen) else { break };
                // Only a job that began changes the footer.
                this.sync_room(&this.session.lock().unwrap());
                this.emit(&app);
                let service = ("сервис", job.provider.code());
                journal::write(journal::Part::Compression, "начато", &[service.clone()]);
                let started = Instant::now();
                let result = run_compaction(&this, &app, &job, budget.whole).await;
                let took = ("длительность", journal::seconds(started.elapsed()));
                match &result {
                    Ok(()) => journal::write(journal::Part::Compression, "завершено", &[took]),
                    Err(_) if job.cancel.load(Ordering::Acquire) => journal::write(journal::Part::Compression, "отменено", &[service]),
                    Err(failure) => journal::write(journal::Part::Compression, "не удалось", &[vec![took], failure_details(failure)].concat()),
                }
                drop(lane);
                if this.closing.load(Ordering::Acquire) { return; }
                {
                    let mut session = this.session.lock().unwrap();
                    session.finish_compaction(&job, result);
                    this.sync_room(&session);
                }
                this.emit(&app);
            }
        }
    });
}

/// What the journal says about one request of a compression: sizes only, never the text.
/// Two lines of one part: the retelling came out too long, and the second request shortened it.
fn part_details(provider: ProviderId, chunk: &context::SummaryChunk, took: Duration, result: &Result<String, Failure>) -> Vec<(&'static str, String)> {
    let last = (chunk.to_entry + usize::from(chunk.to_byte > 0)).saturating_sub(1);
    let mut details = vec![
        ("сервис", provider.code()), ("часть", chunk.id.to_string()), ("реплики", format!("{}-{last}", chunk.from_entry)),
        ("запрос", format!("{}Б", chunk.prompt.len())), ("пересказ", result.as_ref().map_or("нет".into(), |text| format!("{}Б", text.len()))),
        ("предел", format!("{}Б", chunk.limit)), ("длительность", journal::seconds(took)),
    ];
    details.extend(result.as_ref().err().map(failure_details).unwrap_or_default());
    details
}

/// Compresses `job` with the service it was made for and shows each saved part in the window.
/// `limit`: the whole budget of a request when the job began.
async fn run_compaction(this: &Arc<Backend>, app: &tauri::AppHandle, job: &compaction::Job, limit: usize) -> Result<(), Failure> {
    compress_job(&this.session, job,
        |chunk, cancel| {
            let (this, app, provider) = (this.clone(), app.clone(), job.provider);
            async move {
                let started = Instant::now();
                let result = this.clients().compress(provider, &chunk.prompt, cancel.clone()).await;
                journal::write(journal::Part::Compression, "часть", &part_details(provider, &chunk, started.elapsed(), &result));
                if result.as_ref().is_err_and(Failure::is_too_long) {
                    let mut view = this.view.lock().unwrap();
                    let card = view.providers.of_mut(provider);
                    let model = card.selected_model.clone();
                    shorten_requests(card, model.as_deref(), 0, limit);
                }
                // A part cancelled for a room, a connection or an answer says nothing about the service.
                if result.is_ok() || !cancel.load(Ordering::Acquire) {
                    // An answer beside it may hold the client for long: then its end brings the catalog to the card.
                    if let Ok(catalog) = this.clients().catalog_snapshot(provider) { this.apply_catalog(provider, catalog); }
                    this.links.lock().unwrap().of(provider).request_done(result.as_ref().map(|_| ()), Instant::now());
                    this.show_links(&app);
                }
                result
            }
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
async fn compress_job<F: std::future::Future<Output = Result<String, Failure>>>(
    session: &Mutex<RoomSession>,
    job: &compaction::Job,
    send: impl Fn(context::SummaryChunk, Arc<AtomicBool>) -> F,
    show: impl Fn(&RoomSession, Result<(), Failure>) -> Result<(), Failure>,
    emit: impl Fn(),
    closing: impl Fn() -> bool,
) -> Result<(), Failure> {
    context::compress_with(job.entries.clone(), job.checkpoint.clone(), job.target, job.limits,
        |chunk| {
            let go_on = session.lock().unwrap().compaction_may_go_on(job);
            if !go_on { job.cancel.store(true, Ordering::Release); }
            let request = go_on.then(|| send(chunk, job.cancel.clone()));
            async move {
                match request {
                    Some(request) => request.await,
                    None => Err(Failure::cancelled()),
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

/// The chats a room can be linked to, the newest first.
#[tauri::command]
async fn list_chats(backend: State<'_, Arc<Backend>>) -> Result<Vec<ChatInfo>, String> {
    let chats = backend.chats.clone();
    tauri::async_runtime::spawn_blocking(move || chats.list()).await.map_err(|_| "Не удалось прочитать список чатов".to_string())
}

/// From now on the answers in the open room `room_id` take this chat into account. Allowed during capture and answers.
#[tauri::command]
async fn link_chat(room_id: String, program: Program, id: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    let (this, chats) = (backend.inner().clone(), backend.chats.clone());
    let chat = tauri::async_runtime::spawn_blocking(move || chats.find(program, &id)).await.ok().flatten()
        .ok_or("Этого чата больше нет на компьютере. Закрой список и открой его заново.")?;
    change_room(&app, &this, |session| session.link_chat(&room_id, chat))?;
    read_chats(&this, &app);
    Ok(())
}

#[tauri::command]
fn unlink_chat(room_id: String, program: Program, id: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    change_room(&app, &backend, |session| session.unlink_chat(&room_id, program, &id))
}

/// Reads the linked chats of the open room beside everything else: a long one takes a while.
fn read_chats(this: &Arc<Backend>, app: &tauri::AppHandle) {
    let links = this.session.lock().unwrap().room.as_ref().map(|room| room.linked_chats.clone()).unwrap_or_default();
    if links.is_empty() { return; }
    let (this, app) = (this.clone(), app.clone());
    tauri::async_runtime::spawn_blocking(move || this.refresh_chats(&app, &links));
}

/// The person wants a translation now: the pauses of the service start anew, and a silent one is checked at once.
/// Goes before the change of the room: in a long wait «Перевести» would have nothing to send with.
fn try_translation_now(app: &tauri::AppHandle, this: &Backend) {
    let Some(provider) = translating_service(&this.view.lock().unwrap().settings) else { return };
    this.links.lock().unwrap().of(provider).tried_by_hand(Instant::now());
    this.show_links(app);
}

/// «Продолжить» after translation stopped or while it waits for its service.
#[tauri::command]
fn continue_translation(room_id: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    try_translation_now(&app, &backend);
    change_room(&app, &backend, |session| session.resume_translation(&room_id))
}

/// «Перевести»: the phrases left without a translation.
#[tauri::command]
fn translate_missed(room_id: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    try_translation_now(&app, &backend);
    change_room(&app, &backend, |session| session.translate_missed(&room_id))
}

/// The model that translates in `provider`. `model_id: None` means «Та же»: the one that answers.
#[tauri::command]
fn select_translation_model(provider: ProviderId, model_id: Option<String>, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    let model = model_id.as_deref().map_or("как для ответов".into(), |model| model_name(Some(model)));
    let before = backend.save_choice(&app, |view| {
        if backend.closes() { return Err("Окно закрывается".into()); }
        put_translation_model(view, provider, model_id)
    })?;
    backend.take_choice(&before);
    journal::write(journal::Part::Connection, "выбор", &[("сервис", provider.code()), ("модель_перевода", model)]);
    // With a model of its own translation does not wait for the model for answers.
    backend.show_links(&app);
    backend.turns.wake();
    Ok(())
}

/// Who translates from now on. `provider: None`: the one that answers, whoever that is. An answer on its way goes on.
#[tauri::command]
fn choose_translator(provider: Option<ProviderId>, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    let before = backend.save_choice(&app, |view| {
        if backend.closes() { return Err("Окно закрывается".into()); }
        put_translator(view, provider)
    })?;
    backend.take_choice(&before);
    journal::write(journal::Part::Connection, "выбор", &[("переводит", provider.map_or("тот же".into(), ProviderId::code))]);
    backend.show_links(&app);
    backend.turns.wake();
    Ok(())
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
        let saved = room.add_speech_shown(source, &text, &result.language, phrase.started_at, |room| {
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
    // Whisper is prepared anew in the background, as at the start of the app, only when the app is not closing:
    // no Whisper starts after a close. Turbo may have come during the talk.
    let anew = {
        let mut view = this.view.lock().unwrap();
        view.listening_ended(status, bar);
        (end.whisper_gave_up || this.turbo.needs_a_restart()) && !this.closes() && view.recognition_may_restart()
    };
    this.emit(app);
    journal::write(journal::Part::Listening, "окончено", &details);
    if anew { this.prepare_audio(app.clone()); }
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

/// Why an answer cannot go in this phase, or None. `name`: what the person calls the service. `reason` is the line of the card.
fn not_ready(name: &str, provider: ProviderId, phase: Phase, reason: &str) -> Option<Failure> {
    Some(Failure::refused(match phase {
        Phase::Working => return None,
        Phase::Checking | Phase::Unavailable => return Some(Failure::unavailable(format!("{name} не отвечает. Попробуй ещё раз"))),
        Phase::SignedOut if matches!(provider, ProviderId::Api(_)) => format!("{name} не принимает ключ. Открой \"Модели\""),
        Phase::SignedOut => format!("Нужен вход в {name}"),
        Phase::Limits if provider == ProviderId::Chatgpt => "Осталось проверить лимит. Открой «Модели»".into(),
        Phase::Limits => "Осталось проверить доплату. Открой «Модели»".into(),
        Phase::Model => format!("Выбери модель {name}"),
        Phase::Auth => format!("Дождись входа в {name}"),
        Phase::Missing => format!("{name} не найден. Проверь путь к программе в настройках"),
        Phase::ExtraUsage | Phase::Unsuitable => reason.into(),
    }))
}

/// What goes after the task on the first line of a request: an answer's line of its kind and the note about screenshots.
/// A summary is requested as detailed but keeps its own task with nothing after it.
fn task_note(summary: bool, detailed: bool, screenshots: &str) -> String {
    if summary { String::new() } else { context::answer_note(detailed, screenshots) }
}

/// `detailed`: Claude thinks and no line asks for brevity. A fast answer is the opposite; a summary is always detailed.
fn begin_generation(app: tauri::AppHandle, this: Arc<Backend>, summary: bool, detailed: bool) -> Result<(), String> {
    let gathering = if summary { "Подвожу итог комнаты…" } else { "Собираю реплики для ответа…" };
    let (provider, cancel, mut chosen_model) = {
        let mut view = this.view.lock().unwrap();
        let provider = service_to_ask(&view.settings, summary)?;
        if view.busy || this.closes() { return Err("Дождись окончания запроса".into()); }
        if view.active_room_id.is_none() || view.history_total == 0 { return Err("Сначала сохрани реплику или включи расшифровку".into()); }
        if summary && view.listening { return Err("Останови расшифровку, чтобы подвести итог".into()); }
        let name = view.settings.title_of(provider);
        let card = view.providers.of(provider);
        if card.loading { return Err("Подключение обновляется. Попробуй ещё раз".into()); }
        let (phase, reason) = state_of(this.links.lock().unwrap().of(provider), provider, card);
        // A silent or unchecked service does not refuse the button: the answer goes after a check.
        if let (false, Some(refusal)) = (phase.can_answer(), not_ready(&name, provider, phase, &reason)) { return Err(refusal.text); }
        let model = card.selected_model.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        *this.answer_cancel.lock().unwrap() = cancel.clone();
        view.busy = true; view.summary_busy = summary; view.clear_error_for_request();
        view.context_status = if phase == Phase::Working { gathering.into() } else { format!("Проверяю {name}…") };
        if !summary { view.answer = AnswerState { model: model.clone(), streaming: true, ..Default::default() }; }
        (provider, cancel, model)
    };
    this.emit(&app);
    tauri::async_runtime::spawn(async move {
        let mut started = Instant::now();
        // What the journal line of this request counts: sizes only, never the text.
        let (mut request_bytes, mut limit, mut picture_count, mut letters) = (0usize, 0usize, 0usize, 0usize);
        // The entries the model did not see whole, and the tokens of the request by the count of the service.
        let (mut missing, mut tokens) = (0usize, 0u64);
        // The same about the linked chats: how much of them went and how long the reading took.
        let mut chats_sent = None;
        let mut turn = None;
        // The request itself began: from here on its end says whether the service works.
        let mut asked = false;
        let result: Result<(), Failure> = async {
            // The answer owns the service: a translation request on its way is cancelled and goes again after it.
            // A background compression goes on beside the answer, unless the service takes one request at a time.
            let (hold, phase) = turn_for_answer(&this.turns, &this.links, provider, || this.phase(provider), || async {
                let check = this.links.lock().unwrap().of(provider).check_started(false);
                let _ = this.run_check(&app, provider, check).await;
            }, || cancel.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire)).await?;
            turn = Some(hold);
            started = Instant::now();
            // Only a check tells the models of a service and their windows.
            {
                let mut view = this.view.lock().unwrap();
                let card = view.providers.of(provider);
                if let Some(refusal) = not_ready(&view.settings.title_of(provider), provider, phase, &card.status) { return Err(refusal); }
                chosen_model = card.selected_model.clone();
                view.context_status = gathering.into();
                if !summary { view.answer.model = chosen_model.clone(); }
            }
            this.emit(&app);
            asked = true;
            let stream_app = app.clone(); let stream_this = this.clone(); let stream_cancel = cancel.clone();
            let on_delta: providers::DeltaSink = Arc::new(move |text| {
                if summary || stream_cancel.load(Ordering::Acquire) || stream_this.closing.load(Ordering::Acquire) { return; }
                let mut view = stream_this.view.lock().unwrap();
                if !text.is_empty() && view.answer.first_token_ms.is_none() { view.answer.first_token_ms = Some(started.elapsed().as_secs_f64() * 1000.0); }
                view.answer.text.push_str(&text); drop(view); stream_this.emit(&stream_app);
            });
            let (room, store) = { let session = this.session.lock().unwrap();
                (session.room.clone().ok_or_else(|| Failure::refused("Комната не открыта"))?, session.store.clone()) };
            // An answer shows the model the screenshots it has not seen; a summary works with the text.
            let pictures = this.view.lock().unwrap().providers.of(provider).model().and_then(|model| model.pictures);
            let mut shots = if summary { Screenshots::default() } else { screenshots_for(&store, &room, provider, pictures) };
            // The linked chats go on beside the room: an answer takes what was said there up to now. A summary is about the room alone.
            if !summary && !room.linked_chats.is_empty() {
                let reading = Instant::now();
                let (backend, handle, links) = (this.clone(), app.clone(), room.linked_chats.clone());
                // A chat that could not be read does not stop the answer: its row says so.
                let _ = tauri::async_runtime::spawn_blocking(move || backend.refresh_chats(&handle, &links)).await;
                check_generation(&this, &cancel)?;
                chats_sent = Some((0, reading.elapsed()));
            }
            let through = room.entries.len();
            let (answer, unseen) = loop {
                let mut sent = None;
                let attempt: Result<_, Failure> = async {
                    let note = task_note(summary, detailed, &shots.note);
                    let budget = budget_of(this.view.lock().unwrap().providers.of(provider), shots.images.len());
                    limit = budget.whole;
                    // The budget counts the whole note.
                    let budget = Budget { whole: budget.whole.saturating_sub(note.len() + 1), ..budget };
                    let (linked, prompt, unseen) = if summary {
                        (String::new(), prepare_context(&this, &app, provider, &cancel, budget.whole, true, &room).await?, None)
                    } else {
                        let may_compress = this.session.lock().unwrap().compactor.button_may_compress();
                        let request = answer_request(&this.chats, &room, budget, || saved_memory(&this.session, &room), may_compress,
                            |left| prepare_context(&this, &app, provider, &cancel, left, false, &room)).await?;
                        if let Some(failure) = &request.failed {
                            // The next answers do not wait for it again, even if this one never comes.
                            this.session.lock().unwrap().compactor.button_failed();
                            journal::write(journal::Part::Compression, "не удалось", &[vec![("сервис", provider.code())], failure_details(failure)].concat());
                        }
                        let unseen = left_out(&room.entries, &request, this.session.lock().unwrap().compactor.button_gave_up(), shots.left_out);
                        missing = request.missing.map_or(0, |(first, last)| last + 1 - first);
                        if let Some((bytes, _)) = &mut chats_sent { *bytes = request.linked.len(); }
                        // The person reads the answer as it comes, so what it goes without stands under it from the start.
                        { let mut view = this.view.lock().unwrap(); view.answer.left_out = unseen.clone(); view.context_status = gathering.into(); }
                        this.emit(&app);
                        (request.linked, request.prompt, unseen)
                    };
                    let prompt = linked + &context::with_task_note(&prompt, &note);
                    check_generation(&this, &cancel)?;
                    // Explicit room history is authoritative; CLI hidden history must not leak between tasks.
                    this.clients().reset_context(provider).await?;
                    check_generation(&this, &cancel)?;
                    (request_bytes, picture_count) = (prompt.len(), shots.images.len());
                    sent = Some(request_bytes);
                    let answer = this.clients().answer(provider, &prompt, &shots.images, on_delta.clone(), cancel.clone(), detailed).await?;
                    Ok((answer, unseen))
                }.await;
                let failure = match attempt { Ok(answered) => break answered, Err(failure) => failure };
                let less = go_with_less(this.view.lock().unwrap().providers.of_mut(provider), chosen_model.as_deref(), &failure, &mut shots, limit, sent);
                let Some(why) = less else { return Err(failure) };
                // What came of this attempt is no beginning of the next one. A summary leaves the answer on the screen alone.
                if !summary { let mut view = this.view.lock().unwrap(); view.answer.text.clear(); view.answer.first_token_ms = None; }
                // It may be a part of the compression, so the journal names the budget and not the size.
                journal::write(journal::Part::Answer, why, &[("сервис", provider.code()), ("предел", format!("{limit}Б"))]);
            };
            letters = answer.text.chars().count();
            tokens = providers::input_tokens(&answer.usage);
            // Pictures take tokens that are not of the text.
            if shots.images.is_empty() { learn_density(this.view.lock().unwrap().providers.of_mut(provider), chosen_model.as_deref(), request_bytes, &answer.usage); }
            check_generation(&this, &cancel)?;
            let mut session = this.session.lock().unwrap();
            check_generation(&this, &cancel)?;
            let saved = if summary {
                session.set_summary(answer.text, through)
            } else {
                // Screenshots taken while the answer was written come after the last entry of the request and wait for the next one.
                if let (true, Some(last)) = (shots.seen, room.entries.last()) { session.screenshots_shown(&last.id); }
                let first_ms = this.view.lock().unwrap().answer.first_token_ms;
                session.add_answer(AnswerState { text: answer.text, model: Some(answer.model), streaming: false,
                    first_token_ms: first_ms, total_ms: Some(started.elapsed().as_secs_f64() * 1000.0), left_out: unseen })
            };
            let saved = this.sync_saved_room(&session, saved).map_err(Failure::refused);
            if !summary { if let Some(room) = &session.room { this.view.lock().unwrap().answer = room.answer.clone(); } }
            saved
        }.await;
        // The answer may have told the real window of the model: from now on the budget counts with it.
        // Shown before the service goes back: translation must not start on a service that has just failed.
        if asked { this.request_done(provider, result.as_ref().map(|_| ())).await; this.show_links(&app); }
        drop(turn);
        // The successful save is the commit point; a later click cannot turn it into a cancellation.
        let cancelled = result.as_ref().is_err_and(|failure| failure.kind == FailureKind::Cancelled);
        {
            let first = if summary { None } else { this.view.lock().unwrap().answer.first_token_ms };
            let mut details = vec![("сервис", provider.code()), ("модель", model_name(chosen_model.as_deref()))];
            if !summary { details.push(("режим", if detailed { "подробный" } else { "быстрый" }.to_string())); }
            details.extend([
                ("запрос", format!("{request_bytes}Б")), ("предел", format!("{limit}Б")), ("токенов", if tokens > 0 { tokens.to_string() } else { "нет".into() }),
                ("не_вошло_реплик", missing.to_string()), ("снимков", picture_count.to_string()),
                ("первые_слова", first.map_or("нет".to_string(), |ms| journal::seconds(Duration::from_secs_f64(ms / 1000.0)))),
                ("всего", journal::seconds(started.elapsed())), ("знаков", letters.to_string()),
                ("исход", if cancelled { "отменён" } else if result.is_err() { "ошибка" } else { "готов" }.to_string()),
            ]);
            if let Some((bytes, took)) = chats_sent { details.extend([("чаты", format!("{bytes}Б")), ("чтение_чатов", journal::seconds(took))]); }
            if let (false, Err(failure)) = (cancelled, &result) { details.extend(failure_details(failure)); }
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
        if let Err(failure) = result {
            if !cancelled { view.error = Some(failure.told()); }
        }
        if let Some(previous) = previous { view.answer = previous; }
        drop(view); this.show_links(&app);
    });
    Ok(())
}

fn check_generation(this: &Backend, cancel: &AtomicBool) -> Result<(), Failure> {
    if cancel.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire) { Err(Failure::cancelled()) } else { Ok(()) }
}

const NO_PICTURES: &str = "Снимки экрана модель не увидела: она их не принимает.";
const LARGE_PICTURES: &str = "Снимки экрана модель не увидела: для сервиса они слишком большие.";

/// The screenshots of an answer.
#[derive(Default)]
struct Screenshots {
    /// The pictures in base64.
    images: Vec<String>,
    /// What the task says about them.
    note: String,
    /// The answer counts them as seen.
    seen: bool,
    /// What stands under the answer when they did not go with it.
    left_out: Option<&'static str>,
}
impl Screenshots {
    /// None goes with the answer, so they wait for another one.
    fn kept_back(left_out: Option<&'static str>) -> Self {
        Self { note: screenshot::NOT_ACCEPTED.into(), left_out, ..Self::default() }
    }
}

/// The unseen screenshots of `room` for an answer from `provider`. A model without pictures sees none of them, so they wait
/// for one that does. `pictures`: what is known about the model. A picture that cannot be read stays behind, so one lost file
/// does not block every answer.
fn screenshots_for(store: &rooms::RoomStore, room: &rooms::Room, provider: ProviderId, pictures: Option<bool>) -> Screenshots {
    use base64::Engine;
    let unseen = room.unseen_screenshots();
    if unseen.is_empty() { return Screenshots::default(); }
    if !providers::accepts_images(provider, pictures) { return Screenshots::kept_back(pictures.map(|_| NO_PICTURES)); }
    let (mut images, mut places) = (Vec::new(), Vec::new());
    for (index, name) in screenshot::chosen(&unseen) {
        if let Ok(bytes) = store.read_screenshot(&room.id, name) {
            images.push(base64::engine::general_purpose::STANDARD.encode(bytes));
            places.push(*index);
        }
    }
    let note = screenshot::note(&places, unseen.len() - places.len());
    Screenshots { images, note, seen: true, left_out: None }
}

/// The service has turned down a request for an answer from `model` under a budget of `limit` bytes. Why the next try goes
/// with less, in the words of the journal. None: it would be the same request. `sent`: how long the refused one was,
/// or None when it was a part of the compression, which takes up to the whole budget.
fn go_with_less(card: &mut ProviderState, model: Option<&str>, failure: &Failure, shots: &mut Screenshots, limit: usize, sent: Option<usize>) -> Option<&'static str> {
    if failure.pictures && !shots.images.is_empty() {
        *shots = Screenshots::kept_back(Some(if providers::api::is_about_size(failure) { LARGE_PICTURES } else { NO_PICTURES }));
        return Some("снимки не приняты");
    }
    // The service counts more tokens than the app, or its model takes less than it told. A shorter budget helps only when it
    // cuts this very request: what still fits goes the same, and is refused again while the person waits.
    let refused = sent.map_or(limit, |sent| sent.min(limit));
    (failure.is_too_long() && shorten_requests(card, model, shots.images.len(), refused)).then_some("запрос слишком длинный")
}

/// The memory of `room` as it is saved now: the background compression moves it on while a request is made.
/// `room` is the copy taken when the request began, so a memory of another room or of entries that came since is not for it.
fn saved_memory(session: &Mutex<RoomSession>, room: &rooms::Room) -> context::MemoryCheckpoint {
    let session = session.lock().unwrap();
    let saved = session.room.as_ref().filter(|open| open.begins_like(room, open.memory_through)).unwrap_or(room);
    context::MemoryCheckpoint { memory: saved.memory.clone(), through: saved.memory_through }
}

/// The prompt of an answer (with `summary`, of a summary) about the whole conversation: what does not fit `budget` the button compresses.
/// `room` is the copy taken when the request began: a request already on its way keeps the preparation it started with.
async fn prepare_context(this: &Arc<Backend>, app: &tauri::AppHandle, provider: ProviderId,
    cancel: &Arc<AtomicBool>, budget: usize, summary: bool, room: &rooms::Room) -> Result<String, Failure> {
    let entry_count = room.entries.len();
    if let Some(prompt) = context::ready_prompt(&room.entries, &saved_memory(&this.session, room), budget, summary, &room.prep) {
        return Ok(prompt);
    }
    // The button compresses itself. It waits for a background compression on its way, and none begins until it ends.
    let _button = this.turns.await_compaction(provider, || cancel.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire)).await?;
    // Meanwhile the background compression may have moved the memory on.
    context::prepare_with(room.entries.clone(), saved_memory(&this.session, room), budget, summary, &room.prep,
        |chunk| {
            let this = this.clone(); let app = app.clone(); let cancel = cancel.clone();
            async move {
                check_generation(&this, &cancel)?;
                this.view.lock().unwrap().context_status = format!("Сжимаю историю · часть {}, реплика {} из {}", chunk.id,
                    (chunk.to_entry + usize::from(chunk.to_byte > 0)).min(entry_count), entry_count);
                this.emit(&app);
                let started = Instant::now();
                let result = this.clients().compress(provider, &chunk.prompt, cancel).await;
                journal::write(journal::Part::Compression, "часть", &part_details(provider, &chunk, started.elapsed(), &result));
                result
            }
        },
        |checkpoint| {
            let mut session = this.session.lock().unwrap();
            check_generation(this, cancel)?;
            let saved = session.save_button_compaction(room, checkpoint);
            this.sync_saved_room(&session, saved).map_err(Failure::refused)
        },
        || cancel.load(Ordering::Acquire) || this.closing.load(Ordering::Acquire),
    ).await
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
    /// A new room with the preparation, linked chats and speech language of the open room with this id.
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
    this.emit(&app);
    read_chats(&this, &app);
    result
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
    backend.view.lock().unwrap().busy = false; backend.emit(&app);
    read_chats(backend.inner(), &app);
    result
}


/// `other_account`: the person changes the account, so the app registers anew.
#[tauri::command]
fn connect_chatgpt(other_account: Option<bool>, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    let this = backend.inner().clone();
    let cancel = this.begin_login(ProviderId::Chatgpt)?; this.show_links(&app);
    tauri::async_runtime::spawn(async move {
        let turn = this.hold_service(ProviderId::Chatgpt).await;
        let open_error = Arc::new(Mutex::new(None::<String>));
        let event_error = open_error.clone(); let event_cancel = cancel.clone(); let event_app = app.clone();
        let emit: providers::EventSink = Arc::new(move |event| {
            let ProviderEvent::AuthUrl { url } = event else { return };
            let result = if !url.starts_with("https://auth.openai.com/") { Err("Неверный адрес входа".to_string()) }
                // The words of the system may hold the address, so they stay out.
                else { event_app.opener().open_url(url, None::<&str>).map_err(|_| "Не удалось открыть браузер".to_string()) };
            if let Err(error) = result { *event_error.lock().unwrap() = Some(error); event_cancel.store(true, Ordering::Release); }
        });
        let result = this.clients().connect_chatgpt(emit, other_account.unwrap_or(false), cancel.clone()).await
            .map_err(|failure| open_error.lock().unwrap().take().map_or(failure, Failure::unavailable));
        this.finish_login(&app, ProviderId::Chatgpt, &cancel, turn, result);
    });
    Ok(())
}

/// "Повторить" on the card of recognition: one more start, unless it works or starts already.
#[tauri::command]
fn retry_recognition(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) {
    if backend.recognition_rests() { backend.prepare_audio(app); }
}

/// A button that downloads the usual model: "Установить", "Продолжить загрузку", "Повторить" and, with `fresh`, "Скачать
/// заново".
#[tauri::command]
fn install_recognition(fresh: bool, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) {
    let state = backend.snapshot();
    // There Turbo stands beside the usual model, and the person has chosen between them.
    if matches!(state.recognition, Some(recognition::Card::Offer { .. })) { backend.turbo.usual_is_chosen(&state); }
    backend.install_usual(&app, fresh);
}

/// "Отменить" on the card of the download. What has come stays on the disk, and Turbo does not come after it.
#[tauri::command]
fn cancel_recognition_install(backend: State<'_, Arc<Backend>>) {
    backend.turbo.queue(false);
    backend.downloads.cancel();
}

/// A button of Turbo, on its card or in the settings.
#[tauri::command]
async fn turbo_action(action: turbo::Action, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    let this = backend.inner();
    let state = this.snapshot();
    match this.turbo.press(action, &state) {
        turbo::Next::Nothing => {}
        turbo::Next::UsualFirst { fresh } => this.install_usual(&app, fresh),
        turbo::Next::Download => this.install_turbo(&app),
        turbo::Next::Cancel => this.turbo_downloads.cancel(),
        turbo::Next::Restart => this.follow_turbo(app.clone()),
    }
    this.emit(&app);
    Ok(())
}

/// A button of the update, beside the rooms or in the settings.
#[tauri::command]
async fn update_action(action: update::Action, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    let this = backend.inner().clone();
    if this.closes() { return Ok(()); }
    match this.updates.press(action, this.occupied()) {
        update::Next::Nothing => {}
        update::Next::Check => {
            let (this, app) = (this.clone(), app.clone());
            tauri::async_runtime::spawn(async move { this.updates.check(true, system_network::client()).await; this.emit(&app); });
        }
        update::Next::Download(cancel) => {
            let (this, app) = (this.clone(), app.clone());
            tauri::async_runtime::spawn(async move { this.updates.download(cancel, download, || this.emit(&app)).await; });
        }
        update::Next::Restart => this.restart_to_update(&app),
        update::Next::Open(page) => app.opener().open_url(page, None::<&str>).map_err(|_| "Не удалось открыть страницу выпуска".to_string())?,
    }
    this.emit(&app);
    Ok(())
}

/// Asks GitHub for a newer version, first when the app has started and has settled down.
fn spawn_update_checks(this: Arc<Backend>, app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        this.updates.clean().await;
        let mut pause = Duration::from_secs(5);
        loop {
            tokio::time::sleep(pause).await;
            pause = this.updates.check(false, system_network::client()).await;
            this.emit(&app);
        }
    });
}

/// The libraries of NVIDIA come with Turbo, from NVIDIA itself: this is what it asks for them.
#[tauri::command]
fn open_nvidia_license(app: tauri::AppHandle) -> Result<(), String> {
    app.opener().open_url("https://docs.nvidia.com/cuda/eula/index.html", None::<&str>).map_err(|_| "Не удалось открыть лицензию NVIDIA".into())
}

/// «Выйти»: the login goes from this computer and is cancelled at OpenAI. The card says if OpenAI did not confirm.
#[tauri::command]
async fn sign_out_chatgpt(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.begin_provider(ProviderId::Chatgpt)?; backend.emit(&app);
    let _turn = backend.hold_service(ProviderId::Chatgpt).await;
    let started = Instant::now();
    let result = backend.clients().sign_out_chatgpt().await;
    let mut details = outcome_details(ProviderId::Chatgpt, Some(started.elapsed()), result.as_ref().map(|_| ()));
    if let Ok(confirmed) = &result { details.push(("отмена_подтверждена", yes_no(*confirmed))); }
    journal::write(journal::Part::Connection, "выход", &details);
    let result = result.map(drop);
    if result.is_ok() { backend.links.lock().unwrap().of(ProviderId::Chatgpt).start_over(None); }
    backend.end_provider(&app, ProviderId::Chatgpt, result)
}

/// Only asks the sign-in to stop: its end shows on the card.
#[tauri::command]
fn cancel_provider_login(provider: ProviderId, backend: State<'_, Arc<Backend>>) {
    if let Some(cancel) = backend.login_cancel.lock().unwrap().get(&provider) { cancel.store(true, Ordering::Release); }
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
    match provider {
        ProviderId::Chatgpt => return connect_chatgpt(None, app, backend),
        // The window opens a form for the key.
        ProviderId::Api(_) => return Err("Сюда входят по ключу. Открой \"Модели\"".into()),
        ProviderId::Claude | ProviderId::Antigravity => {}
    }
    let this = backend.inner().clone();
    let cancel = this.begin_login(provider)?; this.show_links(&app);
    tauri::async_runtime::spawn(async move {
        let turn = this.hold_service(provider).await;
        let clients = this.clients();
        let result = match provider {
            ProviderId::Claude => clients.login_claude(cancel.clone()).await,
            _ => clients.login_antigravity(cancel.clone()).await,
        };
        this.finish_login(&app, provider, &cancel, turn, result);
    });
    Ok(())
}

#[tauri::command]
async fn confirm_claude_subscription(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.begin_provider(ProviderId::Claude)?; backend.emit(&app);
    let _turn = backend.hold_service(ProviderId::Claude).await;
    // Claude Code may have news about paid use: its «on» is stronger than the word of the person.
    let check = backend.links.lock().unwrap().of(ProviderId::Claude).check_started(false);
    let result = backend.run_check(&app, ProviderId::Claude, check).await
        .and_then(|()| backend.clients().confirm_claude_subscription().map(drop));
    backend.end_provider(&app, ProviderId::Claude, result)
}

#[tauri::command]
fn open_provider_usage(provider: ProviderId, app: tauri::AppHandle) -> Result<(), String> {
    let url = match provider {
        ProviderId::Chatgpt => "https://chatgpt.com/settings/usage",
        ProviderId::Claude => "https://claude.ai/settings/usage",
        ProviderId::Antigravity => return Err("Лимиты Antigravity доступны в официальном клиенте".into()),
        ProviderId::Api(_) => return Err("Расходы показывает сам сервис".into()),
    };
    app.opener().open_url(url, None::<&str>).map_err(|_| "Не удалось открыть настройки подписки".into())
}

#[tauri::command]
async fn confirm_budget(percent: u8, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.begin_provider(ProviderId::Chatgpt)?; backend.emit(&app);
    let _turn = backend.hold_service(ProviderId::Chatgpt).await;
    let result = backend.clients().confirm_budget(percent).await.map(drop);
    backend.end_provider(&app, ProviderId::Chatgpt, result)
}

/// «Проверить сейчас». The result shows on the card, not in the red bar.
#[tauri::command]
async fn refresh_models(provider: ProviderId, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.begin_action(provider, |_| {})?;
    // It takes the place of a check on its way.
    let check = backend.links.lock().unwrap().of(provider).check_started(true);
    backend.show_links(&app);
    let _turn = backend.turns.hold(provider).await;
    let _ = backend.run_check(&app, provider, check).await;
    Ok(())
}

/// The list of models or the window with the services appeared or went. Appeared: the services that do not work and
/// old lists of models are checked.
#[tauri::command]
fn show_services(shown: bool, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) {
    backend.services_shown.store(shown, Ordering::Release);
    if shown {
        let view = backend.view.lock().unwrap();
        let mut links = backend.links.lock().unwrap();
        for provider in view.settings.services() {
            links.of(provider).window_opened(provider, view.providers.of(provider), Instant::now());
        }
    }
    backend.show_links(&app);
}

/// Who answers from now on. `provider: None`: nobody, only transcription. `model_id`: its model for answers, from its
/// list or the saved one; None leaves the model as it is.
#[tauri::command]
async fn choose_service(provider: Option<ProviderId>, model_id: Option<String>, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    let saved = provider.and_then(|provider| answer_model(&backend.view.lock().unwrap().settings, provider));
    let put = |view: &mut AppState| put_service(view, provider, model_id.as_deref());
    if let (Some(provider), Some(model)) = (provider, model_id.as_deref().filter(|model| saved.as_deref() != Some(model))) {
        return backend.change_model(&app, provider, model, put).await;
    }
    // The client knows the saved model already. It is not touched, so a silent service never delays a choice.
    let before = backend.save_answer_choice(&app, put)?;
    backend.take_choice(&before);
    backend.journal_choice(provider);
    backend.show_links(&app);
    backend.turns.wake();
    Ok(())
}

/// The model of `provider` for answers, whoever answers now.
#[tauri::command]
async fn select_model(provider: ProviderId, model_id: String, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.change_model(&app, provider, &model_id, |view| put_model(view, provider, &model_id)).await
}

#[tauri::command]
async fn update_settings(mut settings: Settings, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    let old = {
        let mut view = backend.view.lock().unwrap();
        let capture_change = view.settings.mic_enabled != settings.mic_enabled || view.settings.system_enabled != settings.system_enabled
            || view.settings.mic_device_id != settings.mic_device_id || view.settings.system_device_id != settings.system_device_id
            || view.settings.antigravity_path != settings.antigravity_path || view.settings.claude_path != settings.claude_path;
        let busy_cli_change = (view.settings.antigravity_path != settings.antigravity_path && (view.providers.antigravity.loading || view.providers.antigravity.auth_pending))
            || (view.settings.claude_path != settings.claude_path && (view.providers.claude.loading || view.providers.claude.auth_pending));
        if view.busy || (view.listening && capture_change) || busy_cli_change || backend.close_requested.load(Ordering::Acquire) || backend.closing.load(Ordering::Acquire) {
            return Err("Останови расшифровку перед сменой устройств и дождись завершения операций".into());
        }
        // Who answers and the models are owned by their own commands, never by an older settings dialog snapshot.
        keep_choice(&mut settings, &view.settings);
        settings.validate()?;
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
    let result: Result<(), String> = async {
        {
            let _write = backend.settings_lock.lock().unwrap();
            { let mut view = backend.view.lock().unwrap();
              // These preferences have dedicated commands; an older dialog cannot overwrite them.
              keep_choice(&mut settings, &view.settings);
              keep_windows(&mut settings, &view.settings);
              view.settings = settings; }
            if let Err(error) = backend.persist_unlocked() {
                let mut view = backend.view.lock().unwrap();
                let current = std::mem::replace(&mut view.settings, old);
                keep_choice(&mut view.settings, &current);
                keep_windows(&mut view.settings, &current);
                return Err(error);
            }
        }
        if changed_antigravity { backend.change_program(ProviderId::Antigravity, new_antigravity_path).await?; }
        if changed_claude { backend.change_program(ProviderId::Claude, new_claude_path).await?; }
        Ok(())
    }.await;
    backend.view.lock().unwrap().busy = false;
    // A new program is checked in the background: the settings do not wait for it.
    backend.show_links(&app);
    result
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
            if this.closing.load(Ordering::Acquire) || this.close_requested.load(Ordering::Acquire) { return Err(CLOSING_WINDOW.into()); }
            let _write = this.settings_lock.lock().unwrap();
            let old = { let view = this.view.lock().unwrap(); (view.settings.hide_from_capture, view.settings.window_opacity) };
            if let Err(error) = dress_windows(&handle, (hide_from_capture, window_opacity), old) {
                this.view.lock().unwrap().window_appearance_applied = false;
                return Err(error);
            }
            { let mut view = this.view.lock().unwrap();
              view.settings.hide_from_capture = hide_from_capture; view.settings.window_opacity = window_opacity;
              view.window_appearance_applied = true; }
            if let Err(error) = this.persist_unlocked() {
                let rollback = dress_windows(&handle, old, (hide_from_capture, window_opacity));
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

/// Gives the main window and the window with the answer one look: hidden from capture or not, and its opacity.
/// When one of them does not take it, both keep the old one. Runs on the thread of the windows.
fn dress_windows(app: &tauri::AppHandle, new: (bool, u8), old: (bool, u8)) -> Result<(), String> {
    let main = app.get_webview_window("main").ok_or("Окно приложения не найдено")?;
    window_appearance::apply(&main, new.0, new.1)?;
    let Some(answer) = app.get_webview_window(answer_window::LABEL) else { return Ok(()); };
    let Err(error) = window_appearance::apply(&answer, new.0, new.1) else { return Ok(()); };
    Err(match window_appearance::apply(&main, old.0, old.1) {
        Ok(()) => error,
        Err(again) => format!("{error}. Не удалось вернуть оформление окна: {again}"),
    })
}

/// The answer goes into a window of its own above all programs, or back into the main window.
#[tauri::command]
async fn set_answer_out(out: bool, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    backend.move_answer(&app, out).await
}

/// Ctrl or Alt on its own asks for an answer, or does not. Allowed during a talk and an answer.
#[tauri::command]
fn set_lone_keys(enabled: bool, app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    {
        let _write = backend.settings_lock.lock().unwrap();
        let before = std::mem::replace(&mut backend.view.lock().unwrap().settings.lone_keys, enabled);
        if let Err(error) = backend.persist_unlocked() {
            backend.view.lock().unwrap().settings.lone_keys = before;
            return Err(error);
        }
    }
    backend.emit(&app);
    Ok(())
}

/// The window with the answer has no room for the models: they open in the main one.
#[tauri::command]
fn show_models(app: tauri::AppHandle, backend: State<'_, Arc<Backend>>) -> Result<(), String> {
    show_main_window(&app)?;
    backend.view.lock().unwrap().models_request_id = backend.menu_requests.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    backend.emit(&app);
    Ok(())
}

/// Ctrl or Alt was pressed on its own in another program. Called in the thread every key waits for.
#[cfg(windows)]
fn answer_to_key(app: &tauri::AppHandle, key: lone_keys::LoneKey) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let this = app.state::<Arc<Backend>>().inner().clone();
        if this.closes() { return; }
        // Behind a minimized window nobody would see the answer.
        if app.get_webview_window("main").is_some_and(|main| main.is_minimized().unwrap_or(false)) {
            if let Err(error) = this.move_answer(&app, true).await { this.fail(&app, error); }
        }
        // A refusal is no news: beside the buttons it always says why there can be no answer now.
        let _ = begin_generation(app, this, false, key.detailed());
    });
}

fn answer_window_event(window: &tauri::Window, event: &tauri::WindowEvent) {
    let backend = window.state::<Arc<Backend>>().inner().clone();
    match event {
        tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) => backend.answer_window_moved(window),
        // Alt+F4 means the same as the cross.
        tauri::WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            let app = window.app_handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = backend.move_answer(&app, false).await { backend.fail(&app, error); }
            });
        }
        _ => {}
    }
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
    let context = tauri::generate_context!();
    // Before anything is open: the installer of an update may be changing the files of the app right now.
    #[cfg(windows)] {
        let own = |place: &str| std::env::var_os(place).map(|data| Path::new(&data).join(&context.config().identifier));
        if std::env::current_exe().ok().zip(own("LOCALAPPDATA")).and_then(|(program, data)| update::folder_for(&program, &data))
            .is_some_and(|folder| update::installer_opens_the_app(&release::Site::github(), &folder)) {
            if let Some(data) = own("APPDATA") { journal::init(data.join("logs")); }
            return journal::write(journal::Part::App, "обновление ещё ставится, приложение откроет установщик", &[]);
        }
    }
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .on_window_event(|window, event| {
            if window.label() == answer_window::LABEL { return answer_window_event(window, event); }
            if window.label() != "main" { return; }
            // The app lives as long as it has a window.
            if let (tauri::WindowEvent::Destroyed, Some(answer)) = (event, window.get_webview_window(answer_window::LABEL)) { let _ = answer.destroy(); }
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
                backend.reopens.store(false, Ordering::Release);
                backend.fail(window.app_handle(), format!("{error}. Окно оставлено открытым, чтобы сохранить текст. Используй восстановление комнаты или экспорт Markdown."));
            } else {
                backend.closed_by_person.store(true, Ordering::Release);
            }
        })
        .invoke_handler(tauri::generate_handler![get_state, dismiss_error, start_listening, stop_listening, refresh_devices,
            request_answer, summarize_room, cancel_answer, create_room, create_room_like, open_room, rename_room,
            pin_room, add_message, load_more_history, export_room, read_screenshot, search_rooms, recover_room, trash_room, restore_room,
            connect_chatgpt, sign_out_chatgpt, connect_provider, cancel_provider_login, confirm_budget, confirm_claude_subscription, open_provider_usage,
            refresh_models, show_services, choose_service, select_model, update_settings, update_window_appearance,
            set_answer_out, set_lone_keys, show_models,
            set_room_language, set_room_translation, set_room_prep, list_chats, link_chat, unlink_chat, continue_translation, translate_missed, select_translation_model, choose_translator,
            open_journal_folder, retry_recognition, install_recognition, cancel_recognition_install,
            update_action, turbo_action, open_nvidia_license, api_connections::api_services, api_connections::look_up_api, api_connections::connect_api,
            api_connections::cancel_api_check, api_connections::disconnect_api, api_connections::open_api_page])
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
            let registration_dir = config_dir.join("chatgpt");
            let saved_settings = fs::read(&settings_file).ok();
            let by_hand = saved_settings.as_deref().is_some_and(core::recognition_by_hand);
            let connections = Store::new(&config_dir);
            let (known, trouble) = connections.load();
            let mut settings = Settings::at_start(saved_settings.as_deref(), &workspace, registration_dir.join("registration.json").is_file(), known);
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
            fs::create_dir_all(&registration_dir)?;
            let work_dir = config_dir.join("antigravity-work");
            let places = recognition::Places::find(&recognition::plain(resource_dir), &recognition::plain(app.path().app_local_data_dir()?),
                Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap());
            // The files of Turbo lie beside the models of the app.
            let turbo = turbo::Turbo::open(places.models.as_deref().and_then(Path::parent).map(|whisper| turbo_files::Files::of(whisper.to_path_buf())));
            let clients = Arc::new(Providers::new(registration_dir, PathBuf::from(&settings.antigravity_path), work_dir, PathBuf::from(&settings.claude_path)).map_err(String::from)?);
            for (provider, model) in [(ProviderId::Chatgpt, &settings.chatgpt_model), (ProviderId::Antigravity, &settings.antigravity_model), (ProviderId::Claude, &settings.claude_model)] {
                clients.remember_model(provider, model.clone());
            }
            for known in &settings.connections { clients.put_api(known.clone(), connections.key(known)); }
            let room_store = rooms::RoomStore::open(config_dir.join("rooms"))?;
            // Only here: a second copy of the app has stopped above, so it never spends the key of this login.
            clients.open_login();
            let data = recognition::plain(app.path().app_local_data_dir()?);
            let updates = update::Updates::open(env!("CARGO_PKG_VERSION").parse()?, release::Site::github(),
                std::env::current_exe().ok().and_then(|program| update::folder_for(&program, &data)), system_network::free_space);
            let mut initial_view = AppState::new(settings);
            // The clients know these from the disk: ChatGPT its login, a connection its key and its models.
            for provider in initial_view.settings.services().into_iter().filter(|provider| matches!(provider, ProviderId::Chatgpt | ProviderId::Api(_))) {
                if let Ok(catalog) = clients.catalog_snapshot(provider) { show_catalog(initial_view.providers.of_mut(provider), catalog); }
            }
            let mut troubles = Vec::from_iter(trouble);
            match room_store.list_available() { Ok((rooms, recoveries)) => { initial_view.rooms = rooms; initial_view.room_recoveries = recoveries; }, Err(error) => troubles.push(error) }
            match room_store.trash_list() { Ok(rooms) => initial_view.trash_rooms = rooms, Err(error) => troubles.push(error) }
            if !troubles.is_empty() { initial_view.error = Some(troubles.join("\n")); }
            let session = Arc::new(Mutex::new(RoomSession::new(room_store)));
            let turns = Turns::new(session.clone());
            for known in &initial_view.settings.connections {
                turns.add(ProviderId::Api(known.id), known.alone());
                journal::write(journal::Part::Connection, "подключение", &connection_details(known));
            }
            let backend = Arc::new(Backend {
                view: Mutex::new(initial_view), emit_lock: Mutex::new(()), session, turns,
                providers: clients, chats: Arc::new(Chats::new(chats::Homes::of_user())), links: Mutex::default(), services_shown: AtomicBool::new(false), transcriber: Mutex::new(None), capture_stop: Mutex::new(None),
                capture_cancel: Mutex::new(None), answer_cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
                login_cancel: Mutex::new(HashMap::new()), api_try: Mutex::default(),
                closing: Arc::new(AtomicBool::new(false)), close_requested: AtomicBool::new(false), menu_requests: AtomicU64::new(0), audio_generation: AtomicU64::new(0),
                starts: recognition::StartGate::default(), downloads: model_download::DownloadGate::default(), turbo,
                turbo_downloads: model_download::DownloadGate::default(), audio_init_threads: Mutex::new(Vec::new()),
                updates, closed_by_person: AtomicBool::new(false), reopens: AtomicBool::new(false),
                settings_file, connections, settings_lock: Mutex::new(()), answer_moves: tokio::sync::Mutex::new(()), answer_place_waits: AtomicBool::new(false),
                #[cfg(windows)]
                lone_keys: Mutex::default(),
                places, by_hand, screenshot_busy: AtomicBool::new(false),
            });
            app.manage(backend.clone());
            let window = app.get_webview_window("main").ok_or("Окно приложения не создано")?;
            #[cfg(windows)]
            let appearance = { let view = backend.view.lock().unwrap(); (view.settings.hide_from_capture, view.settings.window_opacity) };
            #[cfg(windows)]
            {
                window_appearance::apply(&window, appearance.0, appearance.1)?;
                window.set_skip_taskbar(true)?;
            }
            window.show()?;
            #[cfg(windows)]
            {
                // The first showing writes the style of the window anew, and its opacity is lost with it.
                window_appearance::apply(&window, appearance.0, appearance.1)?;
                backend.view.lock().unwrap().window_appearance_applied = true;
            }
            if backend.view.lock().unwrap().settings.answer_out {
                let (this, app) = (backend.clone(), app.handle().clone());
                tauri::async_runtime::spawn(async move { if let Err(error) = this.move_answer(&app, true).await { this.fail(&app, error); } });
            }
            install_hotkeys(app.handle(), &backend);
            backend.prepare_audio(app.handle().clone());
            spawn_translation(backend.clone(), app.handle().clone());
            spawn_compaction(backend.clone(), app.handle().clone());
            spawn_update_checks(backend.clone(), app.handle().clone());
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
            {
                let (watching, handle) = (backend.clone(), app.handle().clone());
                backend.providers.watch(Arc::new(move |event| match event {
                    // Claude Code repeats a request by itself: the card says so at once, long before the request gives up.
                    ProviderEvent::Retrying { provider, reason } => {
                        watching.links.lock().unwrap().of(provider).retrying(&reason, Instant::now());
                        watching.show_links(&handle);
                    }
                    // Translation waited for it beside a long compression.
                    ProviderEvent::Resumed { provider } => {
                        watching.links.lock().unwrap().of(provider).resumed();
                        watching.show_links(&handle);
                    }
                    ProviderEvent::Renewed { took, failure } => {
                        let details = outcome_details(ProviderId::Chatgpt, Some(took), failure.as_ref().map_or(Ok(()), Err));
                        journal::write(journal::Part::Connection, "продление", &details);
                    }
                    ProviderEvent::AuthUrl { .. } => {}
                }));
            }
            {
                let view = backend.view.lock().unwrap();
                let mut links = backend.links.lock().unwrap();
                // A service that has nothing to do waits until the person looks at it.
                for provider in view.settings.services().into_iter().filter(|provider| checks_allowed(&view.settings, *provider, false)) {
                    links.of(provider).window_opened(provider, view.providers.of(provider), Instant::now());
                }
            }
            backend.show_links(app.handle());
            let services = backend.view.lock().unwrap().settings.services();
            for provider in services { spawn_checks(backend.clone(), app.handle().clone(), provider); }
            Ok(())
        })
        .build(context)
        .expect("Не удалось запустить While We Talk");
    app.run(|app, event| {
        if let tauri::RunEvent::Exit = event {
            journal::write(journal::Part::App, "закрытие", &[]);
            if let Some(shortcuts) = app.try_state::<tauri_plugin_global_shortcut::GlobalShortcut<tauri::Wry>>() { let _ = shortcuts.unregister_all(); }
            let backend = app.state::<Arc<Backend>>();
            backend.shutdown();
            #[cfg(windows)]
            backend.install_update();
        }
    });
}

#[cfg(test)]
mod close_tests {
    use super::*;
    /// A link whose first check found nothing wrong.
    fn checked() -> Link {
        let mut link = Link::default();
        let check = link.check_started(false);
        link.check_done(&check, Ok(()), Instant::now());
        link
    }
    #[test]
    fn the_journal_gets_the_outcome_and_the_code_of_a_refusal() {
        let line = |result: Result<(), &Failure>| {
            let details = outcome_details(ProviderId::Claude, Some(Duration::from_millis(1240)), result);
            details.iter().map(|(key, value)| format!("{key}={value}")).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(line(Ok(())), "сервис=claude исход=готов длительность=1.24с");
        assert_eq!(line(Err(&Failure::signed_out("Вход истёк").with_code("401"))), "сервис=claude исход=ошибка длительность=1.24с код=401 ошибка=Вход истёк");
        assert_eq!(line(Err(&Failure::unavailable("Нет связи"))), "сервис=claude исход=ошибка длительность=1.24с ошибка=Нет связи");
        assert_eq!(line(Err(&Failure::cancelled())), "сервис=claude исход=отменён длительность=1.24с");
        // The words of the service may name an account.
        let told = Failure { said: Some("Organization org-123 is over its limit".into()), ..Failure::refused("Кончились деньги на счёте") };
        assert_eq!(line(Err(&told)), "сервис=claude исход=ошибка длительность=1.24с ошибка=Кончились деньги на счёте");
    }
    fn ready() -> ProviderState {
        ProviderState { connected: true, budget_confirmed: true, selected_model: Some("example".into()),
            models: vec![UiModel { id: "example".into(), name: "Example".into(), ..Default::default() }], ..Default::default() }
    }
    #[test]
    fn a_refused_background_request_shows_on_the_card_unless_a_login_owns_it() {
        let mut link = checked();
        assert_eq!(state_of(&link, ProviderId::Claude, &ready()), (Phase::Working, String::new()));
        // The service turned the login down: the card says so, as after a refused answer.
        link.request_done(Err(&Failure::signed_out("Вход в Claude Code истёк")), Instant::now());
        let mut card = ready();
        show_catalog(&mut card, Catalog::default());
        assert!(!card.connected && card.models.is_empty() && card.selected_model.is_none());
        assert_eq!(state_of(&link, ProviderId::Claude, &card), (Phase::SignedOut, "Вход в Claude Code истёк".into()));
        // A sign-in or a short change that owns the card goes on.
        let mut card = ProviderState { loading: true, auth_pending: true, ..ready() };
        show_catalog(&mut card, Catalog::default());
        assert!(card.loading && card.auth_pending);
        assert_eq!(state_of(&link, ProviderId::Claude, &card), (Phase::Auth, String::new()));
    }
    #[test]
    fn a_word_about_the_login_shows_when_nothing_else_is_wrong() {
        let note = "Вход не сохранился: после перезапуска понадобится войти снова";
        let mut link = checked();
        let mut card = ready();
        show_catalog(&mut card, Catalog { note: Some(note.into()), connected: true, budget_confirmed: true, selected: Some("example".into()),
            registered: true, app_name: Some("While We Talk".into()),
            models: vec![providers::ModelOption { id: "example".into(), name: "Example".into(), context_window: None, pictures: None }], ..Default::default() });
        assert_eq!(state_of(&link, ProviderId::Chatgpt, &card), (Phase::Working, note.into()));
        assert_eq!((card.registered, card.app_name.as_deref()), (true, Some("While We Talk")), "имя приложения для настроек ChatGPT");
        let check = link.check_started(false);
        link.check_done(&check, Err(&Failure::unavailable("Нет связи с OpenAI")), Instant::now());
        assert_eq!(state_of(&link, ProviderId::Chatgpt, &card), (Phase::Unavailable, "Нет связи с OpenAI".into()));
        // Signed out: the link knows no reason, the client does.
        show_catalog(&mut card, Catalog { note: Some("Вход стёрт на компьютере".into()), ..Default::default() });
        assert_eq!(state_of(&Link::default(), ProviderId::Chatgpt, &card), (Phase::SignedOut, "Вход стёрт на компьютере".into()));
    }
    #[test]
    fn the_login_of_chatgpt_is_renewed_ahead_only_while_it_has_work() {
        let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
        view.settings.provider = "chatgpt".into();
        assert!(renewal_due(&view, Some(Duration::ZERO)));
        assert!(!renewal_due(&view, Some(Duration::from_secs(1))) && !renewal_due(&view, None));
        view.settings.provider = "claude".into();
        assert!(!renewal_due(&view, Some(Duration::ZERO)));
        // It translates: beside Claude, then while nobody answers.
        view.settings.translation_provider = Some("chatgpt".into());
        assert!(renewal_due(&view, Some(Duration::ZERO)));
        view.settings.only_transcription = true;
        assert!(renewal_due(&view, Some(Duration::ZERO)));
    }
    #[test]
    fn only_transcription_asks_no_service() {
        let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
        view.providers.chatgpt = ProviderState { phase: Phase::Working, ..ready() };
        assert_eq!(chosen_service(&view.settings), Some(ProviderId::Chatgpt));
        assert_eq!([service_to_ask(&view.settings, false), service_to_ask(&view.settings, true)], [Ok(ProviderId::Chatgpt), Ok(ProviderId::Chatgpt)]);
        assert!(compaction_service(&view).is_some() && renewal_due(&view, Some(Duration::ZERO)));
        view.settings.only_transcription = true;
        assert_eq!(chosen_service(&view.settings), None);
        assert_eq!(compaction_service(&view), None);
        assert!(!renewal_due(&view, Some(Duration::ZERO)));
        assert_eq!(service_to_ask(&view.settings, false).unwrap_err(), "Сейчас выбрана только расшифровка. Для ответа выбери модель");
        assert_eq!(service_to_ask(&view.settings, true).unwrap_err(), "Сейчас выбрана только расшифровка. Для итога выбери модель");
    }
    /// ChatGPT answers. Claude lists sonnet and opus, and nothing of it is saved yet.
    fn choosing() -> AppState {
        let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
        let models = ["sonnet", "opus"].map(|id| UiModel { id: id.into(), name: id.into(), ..Default::default() });
        view.providers.claude = ProviderState { selected_model: Some("sonnet".into()), models: models.into(), ..ready() };
        view
    }
    /// DeepSeek is connected by a key and answers. It lists two models.
    pub(super) fn connected() -> AppState {
        let connection = providers::api::Connection { id: 3, service: "deepseek".into(), name: "DeepSeek".into(), model: Some("chat".into()), ..Default::default() }.settled();
        let mut view = AppState::new(Settings { connections: vec![connection], provider: "api-3".into(), ..Settings::defaults(Path::new("C:/test")) });
        let models = ["chat", "coder"].map(|id| UiModel { id: id.into(), name: id.into(), ..Default::default() });
        *view.providers.of_mut(ProviderId::Api(3)) = ProviderState { selected_model: Some("chat".into()), models: models.into(), ..ready() };
        view
    }
    /// The last service, whether nobody answers, the saved model of Claude.
    fn choice(view: &AppState) -> (&str, bool, Option<&str>) {
        (view.settings.provider.as_str(), view.settings.only_transcription, view.settings.claude_model.as_deref())
    }
    #[test]
    fn a_service_and_its_model_are_chosen_together() {
        let mut view = choosing();
        put_service(&mut view, Some(ProviderId::Claude), Some("opus")).unwrap();
        assert_eq!(choice(&view), ("claude", false, Some("opus")));
        put_service(&mut view, None, None).unwrap();
        assert_eq!(choice(&view), ("claude", true, Some("opus")), "последний сервис и его модель остаются");
        view.providers.claude.models.clear();
        put_service(&mut view, Some(ProviderId::Claude), Some("opus")).unwrap();
        assert_eq!(choice(&view), ("claude", false, Some("opus")), "сохранённую модель можно выбрать до каталога");
        view.settings.only_transcription = true;
        assert_eq!(put_service(&mut view, Some(ProviderId::Chatgpt), Some("gpt-gone")).unwrap_err(), "Модель отсутствует в каталоге. Обнови список моделей.");
        assert_eq!(choice(&view), ("claude", true, Some("opus")));
        put_service(&mut view, Some(ProviderId::Chatgpt), None).unwrap();
        assert_eq!(choice(&view), ("chatgpt", false, Some("opus")), "сервис без модели оставляет модели как есть");
    }
    #[test]
    fn who_translates_is_who_answers_until_another_one_is_chosen() {
        let (ours, mut view) = (ProviderId::Api(3), connected());
        for (answers, chosen, translates) in [
            (Some(ProviderId::Claude), None, Some(ProviderId::Claude)),
            (None, None, None),
            (Some(ProviderId::Claude), Some("api-3"), Some(ours)),
            (None, Some("api-3"), Some(ours)),
            (Some(ours), Some("api-3"), Some(ours)),
            // The one that was chosen is gone: whoever answers does not step in.
            (Some(ProviderId::Claude), Some("nobody"), None),
            (Some(ProviderId::Claude), Some("api-7"), None),
        ] {
            put_service(&mut view, answers, None).unwrap();
            view.settings.translation_provider = chosen.map(Into::into);
            assert_eq!([chosen_service(&view.settings), translating_service(&view.settings)], [answers, translates], "{answers:?} {chosen:?}");
        }
    }
    #[test]
    fn a_translator_is_chosen_apart_from_who_answers() {
        let mut view = connected();
        let roles = |view: &AppState| [chosen_service(&view.settings), translating_service(&view.settings)];
        put_translator(&mut view, Some(ProviderId::Claude)).unwrap();
        assert_eq!(roles(&view), [Some(ProviderId::Api(3)), Some(ProviderId::Claude)]);
        assert_eq!(put_translator(&mut view, Some(ProviderId::Api(7))), Err(providers::GONE.into()));
        assert_eq!(roles(&view), [Some(ProviderId::Api(3)), Some(ProviderId::Claude)], "отказ ничего не меняет");
        // A choice of its own stays its own, even while the same service answers.
        put_service(&mut view, Some(ProviderId::Claude), None).unwrap();
        put_service(&mut view, Some(ProviderId::Chatgpt), None).unwrap();
        assert_eq!(roles(&view), [Some(ProviderId::Chatgpt), Some(ProviderId::Claude)]);
        put_translator(&mut view, None).unwrap();
        assert_eq!(roles(&view), [Some(ProviderId::Chatgpt); 2]);
    }
    #[test]
    fn another_model_of_a_service_leaves_who_answers() {
        let mut view = choosing();
        put_model(&mut view, ProviderId::Claude, "opus").unwrap();
        assert_eq!(choice(&view), ("chatgpt", false, Some("opus")));
        assert_eq!(put_model(&mut view, ProviderId::Claude, "haiku").unwrap_err(), "Модель отсутствует в каталоге. Обнови список моделей.");
        assert_eq!(choice(&view), ("chatgpt", false, Some("opus")));
    }
    #[test]
    fn a_choice_that_is_not_saved_goes_back() {
        let (lock, view) = (Mutex::new(()), Mutex::new(choosing()));
        view.lock().unwrap().settings.only_transcription = true;
        // Meanwhile the window got another opacity: only the choice goes back.
        let saved = change_choice(&lock, &view, |view| put_service(view, Some(ProviderId::Claude), Some("opus")),
            || { view.lock().unwrap().settings.window_opacity = 70; Err("Не удалось сохранить настройки".into()) });
        assert_eq!(saved.unwrap_err(), "Не удалось сохранить настройки");
        let refused = change_choice(&lock, &view, |_| Err("Дождись ответа или отмени его".into()), || panic!("нечего сохранять"));
        assert_eq!(refused.unwrap_err(), "Дождись ответа или отмени его");
        assert_eq!(choice(&view.lock().unwrap()), ("chatgpt", true, None));
        assert_eq!(view.lock().unwrap().settings.window_opacity, 70);
        let before = change_choice(&lock, &view, |view| put_service(view, Some(ProviderId::Claude), Some("opus")), || Ok(())).unwrap();
        assert_eq!((before.provider.as_str(), before.only_transcription), ("chatgpt", true), "настройки, какими они были");
        assert_eq!(choice(&view.lock().unwrap()), ("claude", false, Some("opus")));
        // Who translates goes back the same way.
        change_choice(&lock, &view, |view| put_translator(view, Some(ProviderId::Antigravity)), || Err("Не удалось сохранить настройки".into())).unwrap_err();
        assert_eq!(view.lock().unwrap().settings.translation_provider, None);
    }
    #[test]
    fn a_sign_in_chooses_its_service_only_when_nobody_was_chosen() {
        let (lock, view) = (Mutex::new(()), Mutex::new(choosing()));
        view.lock().unwrap().settings.only_transcription = true;
        let failed = choose_after_login(&lock, &view, ProviderId::Claude, || Err("Не удалось сохранить настройки".into()));
        assert_eq!(failed.unwrap_err(), "Не удалось сохранить настройки");
        assert_eq!(choice(&view.lock().unwrap()), ("chatgpt", true, None), "по-прежнему никто");
        let before = choose_after_login(&lock, &view, ProviderId::Claude, || Ok(())).unwrap().expect("сервис выбран сейчас");
        assert!(before.only_transcription);
        assert_eq!(choice(&view.lock().unwrap()), ("claude", false, None));
        // Another service answers already: it stays, and there is nothing to save.
        assert!(choose_after_login(&lock, &view, ProviderId::Chatgpt, || panic!("нечего сохранять")).unwrap().is_none());
        assert_eq!(choice(&view.lock().unwrap()), ("claude", false, None));
    }
    #[test]
    fn a_sign_in_to_the_translator_does_not_make_it_answer() {
        let (lock, view) = (Mutex::new(()), Mutex::new(choosing()));
        put_service(&mut view.lock().unwrap(), None, None).unwrap();
        put_translator(&mut view.lock().unwrap(), Some(ProviderId::Claude)).unwrap();
        let answers = || chosen_service(&view.lock().unwrap().settings);
        assert!(choose_after_login(&lock, &view, ProviderId::Claude, || panic!("нечего сохранять")).unwrap().is_none());
        assert_eq!(answers(), None, "человек чинит перевод, а отвечать никого не просил");
        assert!(choose_after_login(&lock, &view, ProviderId::Chatgpt, || Ok(())).unwrap().is_some());
        assert_eq!(answers(), Some(ProviderId::Chatgpt), "вход в другой сервис выбирает его, как раньше");
    }
    #[test]
    fn a_connection_is_chosen_with_its_models_like_a_subscription() {
        let (ours, mut view) = (ProviderId::Api(3), connected());
        assert_eq!(chosen_service(&view.settings), Some(ours));
        put_service(&mut view, Some(ours), Some("coder")).unwrap();
        put_translation_model(&mut view, ours, Some("chat".into())).unwrap();
        assert_eq!([answer_model(&view.settings, ours), translation_model(&view.settings, ours)], [Some("coder".into()), Some("chat".into())]);
        let kept = &view.settings.connections[0];
        assert_eq!((kept.model.as_deref(), kept.translation_model.as_deref()), (Some("coder"), Some("chat")), "обе модели лежат в подключении");
        for refused in [put_model(&mut view, ours, "gone"), put_translation_model(&mut view, ours, Some("gone".into()))] {
            assert_eq!(refused, Err(NO_SUCH_MODEL.into()));
        }
        let line = choice_details(&view, Some(ours)).iter().map(|(key, value)| format!("{key}={value}")).collect::<Vec<_>>().join(" ");
        assert_eq!(line, "сервис=api-3 модель=coder");
        // The form of the settings knows nothing of connections, so they come from what is now.
        let mut form = Settings::defaults(Path::new("C:/test"));
        keep_choice(&mut form, &view.settings);
        assert_eq!((form.provider.as_str(), &form.connections), ("api-3", &view.settings.connections));
        assert!(form.validate().is_ok());
        // One that is gone is neither chosen nor changed.
        view.settings.connections.clear();
        assert_eq!(chosen_service(&view.settings), None);
        for refused in [put_service(&mut view, Some(ours), None), put_model(&mut view, ours, "chat"), put_translation_model(&mut view, ours, None)] {
            assert_eq!(refused, Err(providers::GONE.into()));
        }
    }
    #[test]
    fn the_journal_gets_a_model_without_the_folders_on_the_way_to_it() {
        let mut view = connected();
        // The programs at home name a model by its file, and the folder may have the name of the person.
        for (model, named) in [("C:\\Users\\Ivan\\models\\qwen.gguf", "qwen.gguf"), ("/home/ivan/qwen.gguf", "qwen.gguf"), ("@cf/meta/llama", "llama"), ("chat", "chat")] {
            view.settings.connections[0].model = Some(model.into());
            assert_eq!(choice_details(&view, Some(ProviderId::Api(3)))[1], ("модель", named.to_string()));
        }
        assert_eq!(model_name(None), "нет");
    }
    #[test]
    fn a_model_that_the_client_refuses_goes_back_and_takes_no_connection_with_it() {
        let (ours, before) = (ProviderId::Api(3), connected());
        let mut view = connected();
        put_service(&mut view, Some(ours), Some("coder")).unwrap();
        // Another service was connected while the client thought.
        view.settings.connections.push(providers::api::Connection { id: 4, ..Default::default() });
        undo_choice(&mut view.settings, &before.settings, ours);
        assert_eq!(answer_model(&view.settings, ours).as_deref(), Some("chat"));
        assert_eq!(view.settings.connections.iter().map(|known| known.id).collect::<Vec<_>>(), [3, 4]);
        // A model of a subscription leaves the connections alone.
        put_model(&mut view, ours, "coder").unwrap();
        view.settings.claude_model = Some("opus".into());
        undo_choice(&mut view.settings, &before.settings, ProviderId::Claude);
        assert_eq!([answer_model(&view.settings, ours).as_deref(), view.settings.claude_model.as_deref()], [Some("coder"), None]);
    }
    #[test]
    fn a_translator_chosen_while_the_client_refuses_a_model_stays() {
        let (ours, before) = (ProviderId::Api(3), connected());
        let mut view = connected();
        put_model(&mut view, ours, "coder").unwrap();
        put_translator(&mut view, Some(ProviderId::Antigravity)).unwrap();
        undo_choice(&mut view.settings, &before.settings, ours);
        assert_eq!((answer_model(&view.settings, ours).as_deref(), translating_service(&view.settings)), (Some("chat"), Some(ProviderId::Antigravity)));
    }
    #[test]
    fn a_model_of_a_connection_that_is_not_saved_goes_back_on_the_disk_too() {
        let (lock, view, written) = (Mutex::new(()), Mutex::new(connected()), Mutex::new(Vec::new()));
        // The connections are written before the settings, and it is the settings that fail.
        let saved = change_choice(&lock, &view, |view| put_model(view, ProviderId::Api(3), "coder"), || {
            written.lock().unwrap().push(answer_model(&view.lock().unwrap().settings, ProviderId::Api(3)).unwrap());
            Err("Не удалось сохранить настройки".into())
        });
        assert_eq!(saved.unwrap_err(), "Не удалось сохранить настройки");
        assert_eq!(written.into_inner().unwrap(), ["coder", "chat"]);
        assert_eq!(answer_model(&view.lock().unwrap().settings, ProviderId::Api(3)).as_deref(), Some("chat"));
    }
    #[test]
    fn the_connections_are_written_before_the_settings_that_name_them() {
        let folder = std::env::temp_dir().join(format!("wwt-settings-{:032x}", rand::random::<u128>()));
        fs::create_dir_all(&folder).unwrap();
        let (file, store, settings) = (folder.join("settings.json"), Store::new(&folder), connected().settings);
        write_settings(&file, &store, &settings).unwrap();
        let again = Settings::at_start(Some(&fs::read(&file).unwrap()), Path::new("C:/test"), true, Store::new(&folder).load().0);
        assert_eq!((again.provider.as_str(), again.only_transcription, again.connections), ("api-3", false, settings.connections.clone()));
        // A list that cannot be written leaves the settings as they were.
        fs::remove_file(folder.join("connections.json")).unwrap();
        fs::create_dir(folder.join("connections.json")).unwrap();
        let mut changed = Settings { whisper_hint: "Омск".into(), ..settings };
        changed.connections[0].model = Some("coder".into());
        assert!(write_settings(&file, &store, &changed).is_err());
        assert!(!fs::read_to_string(&file).unwrap().contains("Омск"));
        fs::remove_dir_all(&folder).unwrap();
    }
    #[test]
    fn the_journal_names_the_choice() {
        let view = choosing();
        let line = |provider| choice_details(&view, provider).iter().map(|(key, value)| format!("{key}={value}")).collect::<Vec<_>>().join(" ");
        assert_eq!(line(Some(ProviderId::Claude)), "сервис=claude модель=sonnet");
        assert_eq!(line(Some(ProviderId::Chatgpt)), "сервис=chatgpt модель=нет");
        assert_eq!(line(None), "сервис=никто");
    }
    #[test]
    fn services_are_checked_only_while_they_have_work_or_are_shown() {
        let now = Instant::now();
        assert_eq!(check_nap(Some(now), true, now), Duration::ZERO);
        assert_eq!(check_nap(Some(now + Duration::from_secs(5)), true, now), Duration::from_secs(5));
        assert_eq!(check_nap(Some(now + Duration::from_secs(300)), true, now), CHECK_NAP, "долгая пауза делится на части");
        assert_eq!((check_nap(Some(now), false, now), check_nap(None, true, now)), (CHECK_NAP, CHECK_NAP));
        let all = ProviderId::SUBSCRIPTIONS.to_vec();
        let checked = |settings: &Settings, shown| all.iter().copied().filter(|provider| checks_allowed(settings, *provider, shown)).collect::<Vec<_>>();
        let mut settings = Settings::defaults(Path::new("C:/test"));
        assert_eq!(checked(&settings, false), all);
        settings.only_transcription = true;
        assert_eq!([checked(&settings, false), checked(&settings, true)], [vec![], all.clone()]);
        // One of them translates while nobody answers: the others stay out of it.
        settings.translation_provider = Some("claude".into());
        assert_eq!([checked(&settings, false), checked(&settings, true)], [vec![ProviderId::Claude], all.clone()]);
        settings.only_transcription = false;
        assert_eq!(checked(&settings, false), all);
    }
    #[test]
    fn background_compression_asks_what_the_answer_button_asks() {
        let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
        view.settings.provider = "claude".into();
        view.providers.claude = ProviderState { phase: Phase::Working, selected_model: Some("sonnet".into()),
            models: vec![UiModel { id: "sonnet".into(), name: "Sonnet".into(), context_window: Some(200_000), ..Default::default() }], ..Default::default() };
        let budget = Budget { whole: 320_000, chats: 160_000 };
        assert_eq!(compaction_service(&view), Some((ProviderId::Claude, budget)));
        view.busy = true;
        assert_eq!(compaction_service(&view), Some((ProviderId::Claude, budget)), "сжатие идёт и во время ответа");
        view.providers.claude.loading = true;
        assert_eq!(compaction_service(&view), None);
        view.providers.claude.loading = false;
        for phase in [Phase::Checking, Phase::Unavailable, Phase::Limits, Phase::ExtraUsage, Phase::Model, Phase::Auth, Phase::SignedOut, Phase::Missing, Phase::Unsuitable] {
            view.providers.claude.phase = phase;
            assert_eq!(compaction_service(&view), None, "{phase:?}");
        }
        view.settings.provider = "antigravity".into();
        view.providers.antigravity = ProviderState { phase: Phase::Working, selected_model: Some("agy".into()),
            models: vec![UiModel { id: "agy".into(), name: "Agy".into(), ..Default::default() }], ..Default::default() };
        assert_eq!(compaction_service(&view), Some((ProviderId::Antigravity, Budget { whole: 52_428, chats: 52_428 })));
    }
    #[test]
    fn the_tokens_told_for_one_model_do_not_count_for_another() {
        let mut card = ProviderState { selected_model: Some("sonnet".into()),
            models: ["sonnet", "opus"].map(|id| UiModel { id: id.into(), name: id.into(), context_window: Some(200_000), ..Default::default() }).into(), ..Default::default() };
        let told = |tokens: usize| serde_json::json!({ "input_tokens": tokens });
        assert_eq!(budget_of(&card, 0), Budget { whole: 320_000, chats: 160_000 });
        learn_density(&mut card, Some("sonnet"), 60_000, &told(15_000));
        assert_eq!(budget_of(&card, 0), Budget { whole: 480_000, chats: 160_000 }, "доля чатов прежняя");
        assert_eq!(budget_of(&card, 2).whole, (160_000 - 6_000) * 3);
        // A request too short to learn from, or without the count, forgets nothing.
        learn_density(&mut card, Some("sonnet"), 100, &told(90));
        learn_density(&mut card, Some("sonnet"), 60_000, &serde_json::Value::Null);
        assert_eq!(budget_of(&card, 0).whole, 480_000);
        card.selected_model = Some("opus".into());
        assert_eq!(budget_of(&card, 0).whole, 320_000);
        // The catalog of a check leaves it on the card.
        card.selected_model = Some("sonnet".into());
        let models = vec![providers::ModelOption { id: "sonnet".into(), name: "Sonnet".into(), context_window: Some(200_000), pictures: None }];
        show_catalog(&mut card, Catalog { connected: true, selected: Some("sonnet".into()), models, ..Default::default() });
        assert_eq!(budget_of(&card, 0).whole, 480_000);
    }
    fn told_window(context_window: Option<usize>) -> ProviderState {
        ProviderState { selected_model: Some("sonnet".into()),
            models: vec![UiModel { id: "sonnet".into(), name: "Sonnet".into(), context_window, ..Default::default() }], ..Default::default() }
    }
    #[test]
    fn a_request_refused_as_too_long_makes_the_next_ones_shorter_for_good() {
        let mut card = told_window(Some(200_000));
        assert!(shorten_requests(&mut card, Some("sonnet"), 0, 320_000));
        assert_eq!(budget_of(&card, 0).whole, 160_000, "байт за токен");
        // Another request went under the old budget, and its refusal came later: it may go again too, no shorter than the first one.
        assert!(shorten_requests(&mut card, Some("sonnet"), 0, 320_000));
        assert_eq!(budget_of(&card, 0).whole, 160_000);
        learn_density(&mut card, Some("sonnet"), 60_000, &serde_json::json!({ "input_tokens": 15_000 }));
        assert_eq!(budget_of(&card, 0).whole, 160_000);
        // Another model starts from what is usual.
        learn_density(&mut card, Some("opus"), 60_000, &serde_json::json!({ "input_tokens": 15_000 }));
        assert_eq!(budget_of(&card, 0).whole, 320_000);
        assert!(!shorten_requests(&mut card, None, 0, 320_000));
    }
    /// Many services behind a key say nothing about the memory of a model, and it may be a small one.
    #[test]
    fn a_window_that_nobody_told_is_found_step_by_step() {
        let mut card = told_window(None);
        for (limit, next) in [(52_428, 26_214), (26_214, 13_107)] {
            assert_eq!(budget_of(&card, 0).whole, limit);
            assert!(shorten_requests(&mut card, Some("sonnet"), 0, limit));
            assert_eq!(budget_of(&card, 0).whole, next);
        }
        assert!(!shorten_requests(&mut card, Some("sonnet"), 0, 13_107));
        // What the service counted never makes a request longer than the careful one.
        let mut card = told_window(None);
        learn_density(&mut card, Some("sonnet"), 60_000, &serde_json::json!({ "input_tokens": 15_000 }));
        assert_eq!(budget_of(&card, 0).whole, 52_428);
    }
    #[test]
    fn a_window_smaller_than_the_service_told_is_found_step_by_step() {
        // The longest request is shorter than the window by any count, so the count is not to blame.
        let mut card = told_window(Some(1_000_000));
        for (limit, next) in [(800_000, 400_000), (400_000, 200_000)] {
            assert_eq!(budget_of(&card, 0).whole, limit);
            assert!(shorten_requests(&mut card, Some("sonnet"), 0, limit));
            assert_eq!(budget_of(&card, 0), Budget { whole: next, chats: next }, "чатам не больше, чем всему запросу");
        }
        // Then it is about something else. The next request does not go the whole way again, and a late refusal changes nothing.
        assert!(!shorten_requests(&mut card, Some("sonnet"), 0, 200_000));
        assert_eq!(budget_of(&card, 0).whole, 200_000);
        assert!(shorten_requests(&mut card, Some("sonnet"), 0, 800_000));
        assert_eq!(budget_of(&card, 0).whole, 200_000);
        // Pictures take their part of the window, and the chats promise the same with them and without.
        let mut card = told_window(Some(200_000));
        learn_density(&mut card, Some("sonnet"), 60_000, &serde_json::json!({ "input_tokens": 44_000 }));
        let limit = budget_of(&card, 2).whole;
        assert!((154_001..160_000).contains(&limit) && shorten_requests(&mut card, Some("sonnet"), 2, limit), "{limit}");
        assert_eq!(budget_of(&card, 2), Budget { whole: 154_000, chats: 160_000 });
    }
    /// The person waits for each refusal, and the same words meet the same one.
    #[test]
    fn a_refused_request_does_not_go_again_unless_it_gets_shorter() {
        let go = |card: &mut ProviderState, limit, sent| go_with_less(card, Some("sonnet"), &Failure::too_long(), &mut Screenshots::default(), limit, sent);
        let mut card = told_window(Some(200_000));
        assert_eq!(budget_of(&card, 0).whole, 320_000);
        // A byte for a token would give 160 000: this request fits there as it is.
        assert!(go(&mut card, 320_000, Some(112_727)).is_some());
        assert_eq!(budget_of(&card, 0).whole, 80_000);
        // No budget cuts this one, so it is about something else, and the next requests stay as long as they were.
        assert_eq!(go(&mut card, 80_000, Some(2_774)), None);
        assert_eq!(budget_of(&card, 0).whole, 80_000);
        // A part of the compression was refused, and the answer has not gone yet: a part takes up to the whole budget.
        assert!(go(&mut card, 80_000, None).is_some());
        assert_eq!(budget_of(&card, 0).whole, 40_000);
        // A request that came out longer than its budget is not asked again for ever.
        assert_eq!(go(&mut card, 40_000, Some(41_000)), None);
    }
    #[test]
    fn the_answer_button_says_what_is_missing() {
        use ProviderId::*;
        let not_ready = |provider, phase, reason: &str| not_ready(&connected().settings.title_of(provider), provider, phase, reason);
        assert_eq!(not_ready(Claude, Phase::Working, ""), None);
        for phase in [Phase::Unavailable, Phase::Checking] {
            assert_eq!(not_ready(Claude, phase, "Нет связи с Claude"), Some(Failure::unavailable("Claude Code не отвечает. Попробуй ещё раз")));
        }
        for (provider, phase, text) in [
            (Claude, Phase::SignedOut, "Нужен вход в Claude Code"),
            (Claude, Phase::Limits, "Осталось проверить доплату. Открой «Модели»"),
            (Chatgpt, Phase::Limits, "Осталось проверить лимит. Открой «Модели»"),
            (Claude, Phase::Model, "Выбери модель Claude Code"),
            (Claude, Phase::Auth, "Дождись входа в Claude Code"),
            (Claude, Phase::Missing, "Claude Code не найден. Проверь путь к программе в настройках"),
            (Claude, Phase::ExtraUsage, "причина"),
            (Claude, Phase::Unsuitable, "причина"),
            (Api(3), Phase::SignedOut, "DeepSeek не принимает ключ. Открой \"Модели\""),
            (Api(3), Phase::Model, "Выбери модель DeepSeek"),
        ] {
            assert_eq!(not_ready(provider, phase, "причина").map(|failure| failure.text).as_deref(), Some(text), "{phase:?}");
        }
    }
    #[test]
    fn the_claude_card_carries_what_claude_code_said_about_extra_usage() {
        use providers::ExtraUsage::{self, *};
        let link = checked();
        let mut card = ProviderState::default();
        let mut shown = |extra_usage: ExtraUsage, budget_confirmed, overage_seen| {
            let model = providers::ModelOption { id: "sonnet".into(), name: "Sonnet".into(), context_window: Some(200_000), pictures: None };
            show_catalog(&mut card, Catalog { connected: true, budget_confirmed, extra_usage, overage_seen, selected: Some("sonnet".into()), models: vec![model], ..Default::default() });
            assert_eq!((card.extra_usage, card.budget_confirmed, card.overage_seen), (extra_usage, budget_confirmed, overage_seen));
            assert_eq!(card.models[0].context_window, Some(200_000), "узнанное окно модели видно на карточке");
            state_of(&link, ProviderId::Claude, &card)
        };
        assert_eq!(shown(On, false, false), (Phase::ExtraUsage, providers::EXTRA_USAGE_ON.into()));
        let (phase, line) = shown(On, false, true);
        assert!(phase == Phase::ExtraUsage && line.contains("Доплата выключена"), "{line}");
        assert_eq!(shown(Off, true, false), (Phase::Working, String::new()));
        assert_eq!(shown(Unknown, false, false), (Phase::Limits, String::new()));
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
mod chat_tests {
    use super::*;
    use chats::{ChatRow, ChatState, Homes};

    const ID: &str = "11111111-1111-4111-8111-111111111111";
    /// The budget of a model that has not told its window.
    const UNKNOWN: Budget = Budget { whole: 52_428, chats: 52_428 };

    /// Claude answers with a model of this window. The room has a small chat, a lost one and a big one.
    fn answering(window: Option<usize>) -> AppState {
        let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
        view.settings.provider = "claude".into();
        let opus = UiModel { id: "opus".into(), name: "Opus".into(), context_window: window, ..Default::default() };
        view.providers.claude = ProviderState { selected_model: Some("opus".into()), models: vec![opus], ..Default::default() };
        let link = LinkedChat { program: Program::ClaudeCode, id: ID.into(), title: "Чат".into(), project: "shop".into() };
        view.linked_chats = [(ChatState::Ready, 10_000), (ChatState::Missing, 0), (ChatState::Ready, 500_000)]
            .map(|(state, bytes)| ChatRow { chat: link.clone(), state, bytes, beginning_lost: false, room: None }).into();
        view
    }
    fn shown(mut view: AppState) -> [Option<usize>; 3] {
        show_chat_rooms(&mut view);
        [0, 1, 2].map(|index| view.linked_chats[index].room)
    }

    #[test]
    fn the_rows_say_how_much_of_each_chat_goes() {
        // A window of 200 000 tokens is a budget of 160 KB; the task, the memory and the screenshots take 25 of them.
        let [small, lost, big] = shown(answering(Some(200_000)));
        assert_eq!((small, lost), (Some(10_000), Some(0)));
        assert!(big.is_some_and(|room| (52_000..60_000).contains(&room)), "{big:?}");
        // A long preparation takes the room of the chats.
        let mut crowded = answering(Some(200_000));
        crowded.room_prep.context = "x".repeat(20_000);
        assert!(shown(crowded)[2].is_some_and(|room| room + 9_000 < big.unwrap()));
        // The usual window of a model that does not name its own.
        assert!(shown(answering(None))[2].is_some_and(|room| (2_000..15_000).contains(&room)));
        // Nobody answers, or the models of the service are not known yet: nothing to promise.
        let mut silent = answering(Some(200_000));
        silent.settings.only_transcription = true;
        assert_eq!(shown(silent), [None; 3]);
        let mut unknown = answering(Some(200_000));
        unknown.providers.claude.models.clear();
        assert_eq!(shown(unknown), [None; 3]);
    }

    /// A folder with a chat of Claude Code of 200 KB, and a room linked to it.
    fn linked_room() -> (PathBuf, Chats, RoomSession) { linked_room_of(200) }
    /// The same with a chat of so many messages, a kilobyte each.
    fn linked_room_of(messages: usize) -> (PathBuf, Chats, RoomSession) {
        let folder = std::env::temp_dir().join(format!("sobesednik-chats-{:032x}", rand::random::<u128>()));
        fs::create_dir_all(folder.join("claude/projects/shop")).unwrap();
        let line = |index: usize| serde_json::json!({"type": "user", "cwd": "/srv/shop", "message": {"content": format!("#{index} {}", "x".repeat(1_000))}});
        fs::write(folder.join(format!("claude/projects/shop/{ID}.jsonl")), (0..messages).map(|index| format!("{}\n", line(index))).collect::<String>()).unwrap();
        let chats = Chats::new(Homes { claude_code: Some(folder.join("claude")), codex: None });
        let link = chats.find(Program::ClaudeCode, ID).unwrap();
        chats.refresh(std::slice::from_ref(&link));
        let mut session = RoomSession::new(rooms::RoomStore::open(folder.join("rooms")).unwrap());
        session.create().unwrap();
        let id = session.room.as_ref().unwrap().id.clone();
        session.link_chat(&id, link).unwrap();
        (folder, chats, session)
    }

    #[test]
    fn the_chats_stand_before_the_task_and_the_whole_request_fits() {
        let (folder, chats, mut session) = linked_room();
        for index in 0..30 { session.add_utterance("system", &format!("Реплика {index}"), Instant::now()).unwrap(); }
        let mut room = session.room.clone().unwrap();
        for window in [None, Some(200_000)] {
            let budget = budget_of(&answering(window).providers.claude, 0);
            let (section, left) = room_for_chats(&chats, &room, budget);
            assert_eq!(section.len() + left, budget.whole);
            assert!(section.len() > budget.chats / 5, "{}", section.len());
            let request = section + &context::answer_prompt(&room.entries, "", 0, left, &room.prep).unwrap();
            assert!(request.len() <= budget.whole);
            let (before, after) = request.split_once("--- КОНЕЦ ЧАТОВ ---\n\n").unwrap();
            assert!(before.contains("#199 ") && after.starts_with("Задача: ") && after.contains("Реплика 29"));
        }
        // The row promises what goes.
        let mut view = answering(Some(200_000));
        view.history_total = room.entries.len();
        view.linked_chats = vec![chats.row(&room.linked_chats[0])];
        show_chat_rooms(&mut view);
        let section = room_for_chats(&chats, &room, budget_of(&view.providers.claude, 0)).0;
        let promised = view.linked_chats[0].room.unwrap();
        assert!(section.len() > promised - 1_500 && section.len() < promised + 1_500, "{} и {promised}", section.len());
        room.linked_chats.clear();
        assert_eq!(room_for_chats(&chats, &room, UNKNOWN), (String::new(), 52_428));
        drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_preparation_that_takes_the_whole_model_leaves_the_chats_out() {
        let (folder, chats, session) = linked_room();
        let mut room = session.room.clone().unwrap();
        room.prep.context = "x".repeat(26_000);
        assert_eq!(room_for_chats(&chats, &room, UNKNOWN), (String::new(), 52_428));
        drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_history_is_compressed_sooner_when_chats_take_their_part() {
        let (folder, chats, mut session) = linked_room();
        for index in 0..45 { session.add_utterance("user", &format!("{index}: {}", "слово ".repeat(25)), Instant::now()).unwrap(); }
        session.compactor.set_listening(true);
        assert!(session.next_compaction(ProviderId::Claude, false, UNKNOWN.whole).is_none(), "без чатов история ещё помещается");
        let left = room_for_chats(&chats, session.room.as_ref().unwrap(), UNKNOWN).1;
        assert!(session.next_compaction(ProviderId::Claude, false, left).is_some());
        drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    /// Adds entries until an answer of the whole conversation takes at least `bytes`.
    fn talk(session: &mut RoomSession, bytes: usize) {
        // Straight into the room: a write to the disk for each of hundreds of phrases takes seconds.
        let entries = &mut session.room.as_mut().unwrap().entries;
        loop {
            let left = bytes.saturating_sub(context::fixed_len(&RoomPrep::default(), entries.len()) + context::history_len(entries, 0));
            if left == 0 { break; }
            // None of them takes 500 bytes, so the last ones go one by one.
            for index in entries.len()..entries.len() + (left / 500).max(1) {
                let source = if index % 2 == 0 { "user" } else { "system" }.into();
                entries.push(core::TranscriptEntry { source, text: format!("<{index}> {}", "слово ".repeat(25)), at: "2026-12-25T10:00:00Z".into(), ..Default::default() });
            }
        }
        session.conversation = core::Conversation::from_entries(entries.clone());
    }
    fn memory_of(session: &RoomSession) -> context::MemoryCheckpoint {
        let room = session.room.as_ref().unwrap();
        context::MemoryCheckpoint { memory: room.memory.clone(), through: room.memory_through }
    }
    /// The request of an answer in the room of `session`, and how many times the button compressed for it.
    async fn asked(chats: &Chats, session: &RoomSession, budget: Budget, may_compress: bool, compressed: Result<String, Failure>) -> (Result<AnswerRequest, Failure>, Vec<usize>) {
        let calls = Mutex::new(Vec::new());
        let request = answer_request(chats, session.room.as_ref().unwrap(), budget, || memory_of(session), may_compress,
            |budget| { calls.lock().unwrap().push(budget); std::future::ready(compressed) }).await;
        (request, calls.into_inner().unwrap())
    }
    fn total(request: &AnswerRequest) -> usize { request.linked.len() + request.prompt.len() }
    fn unused() -> Result<String, Failure> { Err(Failure::refused("Сжатие не нужно")) }

    #[tokio::test]
    async fn the_linked_chats_give_way_before_anything_is_compressed_or_left_out() {
        let (folder, chats, mut session) = linked_room();
        let usual = room_for_chats(&chats, session.room.as_ref().unwrap(), UNKNOWN).0.len();
        talk(&mut session, 20_000);
        let (request, calls) = asked(&chats, &session, UNKNOWN, true, unused()).await;
        let request = request.unwrap();
        assert!(!request.chats_gave_way && request.linked.len() + 200 > usual, "{} из {usual}", request.linked.len());
        // The conversation takes a part of the room of the chats, and all of it goes.
        talk(&mut session, 52_428 - usual / 2);
        let last = session.room.as_ref().unwrap().entries.len() - 1;
        let (shorter, more) = asked(&chats, &session, UNKNOWN, true, unused()).await;
        let shorter = shorter.unwrap();
        assert!(shorter.chats_gave_way && shorter.linked.len() * 4 >= usual && shorter.linked.len() < usual, "{} из {usual}", shorter.linked.len());
        assert!(total(&shorter) <= UNKNOWN.whole && total(&shorter) + 3_000 > UNKNOWN.whole, "{}", total(&shorter));
        assert!(shorter.linked.contains("#199 ") && shorter.prompt.contains("<0> ") && shorter.prompt.contains(&format!("<{last}> ")));
        assert_eq!((shorter.missing, shorter.failed, calls.len() + more.len()), (None, None, 0));
        drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[tokio::test]
    async fn on_a_call_an_answer_goes_at_once_with_the_newest_entries() {
        let (folder, chats, mut session) = linked_room();
        let usual = room_for_chats(&chats, session.room.as_ref().unwrap(), UNKNOWN).0.len();
        talk(&mut session, 100_000);
        let last = session.room.as_ref().unwrap().entries.len() - 1;
        let (request, calls) = asked(&chats, &session, UNKNOWN, false, unused()).await;
        let request = request.unwrap();
        assert!(calls.is_empty());
        let (first, missing) = request.missing.unwrap();
        assert_eq!(first, 0);
        assert!(!request.prompt.contains(&format!("<{missing}> ")) && request.prompt.contains(&format!("<{}> ", missing + 1)) && request.prompt.contains(&format!("<{last}> ")));
        assert!(request.chats_gave_way && request.linked.len() <= usual / 4 && request.linked.contains("#199 "), "{} из {usual}", request.linked.len());
        assert!(total(&request) <= UNKNOWN.whole && total(&request) + 1_500 > UNKNOWN.whole, "{}", total(&request));
        drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[tokio::test]
    async fn a_small_chat_that_gives_way_does_not_vanish() {
        let (folder, chats, mut session) = linked_room_of(5);
        let usual = room_for_chats(&chats, session.room.as_ref().unwrap(), UNKNOWN).0;
        assert!(usual.contains("#0 ") && usual.len() < 8_000, "{}", usual.len());
        talk(&mut session, 100_000);
        let request = asked(&chats, &session, UNKNOWN, false, unused()).await.0.unwrap();
        // A quarter of it would be too little to send at all.
        assert!(request.chats_gave_way && request.linked.contains("#4 ") && request.linked.len() < usual.len() / 2, "{}", request.linked.len());
        assert!(request.missing.is_some() && total(&request) <= UNKNOWN.whole);
        drop(session);
        fs::remove_dir_all(folder).unwrap();
        // One of a kilobyte goes whole.
        let (folder, chats, mut session) = linked_room_of(1);
        let usual = room_for_chats(&chats, session.room.as_ref().unwrap(), UNKNOWN).0;
        talk(&mut session, 100_000);
        let request = asked(&chats, &session, UNKNOWN, false, unused()).await.0.unwrap();
        assert!(usual.contains("#0 ") && !request.chats_gave_way && request.linked == usual, "{}", request.linked.len());
        drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[tokio::test]
    async fn a_compression_that_fails_does_not_take_the_answer_away() {
        let (folder, chats, mut session) = linked_room();
        talk(&mut session, 100_000);
        let (usual, left) = room_for_chats(&chats, session.room.as_ref().unwrap(), UNKNOWN);
        // It works: its prompt goes with the usual chats.
        let (request, calls) = asked(&chats, &session, UNKNOWN, true, Ok("Сжатый запрос".into())).await;
        assert_eq!(request.unwrap(), AnswerRequest { linked: usual, prompt: "Сжатый запрос".into(), chats_gave_way: false, missing: None, failed: None });
        assert_eq!(calls, [left]);
        // It fails: the newest entries go with the memory that its first part has saved.
        let failure = Failure::unavailable("OpenAI не ответила");
        let compressed = Mutex::new(false);
        let room = session.room.as_ref().unwrap();
        let memory = || if *compressed.lock().unwrap() { context::MemoryCheckpoint { memory: "Первая часть".into(), through: 5 } } else { memory_of(&session) };
        let request = answer_request(&chats, room, UNKNOWN, memory, true, |_| { *compressed.lock().unwrap() = true; std::future::ready(Err(failure.clone())) }).await.unwrap();
        assert_eq!((request.missing.unwrap().0, request.failed.as_ref()), (5, Some(&failure)));
        assert!(request.prompt.contains("Первая часть") && total(&request) <= UNKNOWN.whole);
        // A cancelled one cancels the answer. A part too long goes again under a shorter budget, and so does the answer.
        // Without a login or a program the answer would fail as well and hide the reason.
        for failure in [Failure::cancelled(), Failure::too_long(), Failure::signed_out("Нужен вход"), Failure::missing("Нет программы"),
            Failure::unsuitable("Не подходит"), Failure::account_changed()] {
            let (request, _) = asked(&chats, &session, UNKNOWN, true, Err(failure.clone())).await;
            assert_eq!(request, Err(failure));
        }
        drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_answer_says_what_the_model_did_not_see() {
        let entries = [0, 1, 2].map(|_| core::TranscriptEntry { at: "2026-12-25T10:00:00Z".into(), ..Default::default() });
        let request = |missing, chats_gave_way| AnswerRequest { linked: String::new(), prompt: String::new(), chats_gave_way, missing, failed: None };
        let said = |missing, gave_up, chats_gave_way| left_out(&entries, &request(missing, chats_gave_way), gave_up, None);
        let missing = context::missing_note(&entries, (0, 1), &chrono::Local);
        assert_eq!(said(None, false, false), None);
        assert_eq!(said(None, true, false), None, "всё вошло: сжимать было незачем");
        assert_eq!(said(Some((0, 1)), false, false), Some(missing.clone()));
        // Under the answer that went without a compression, and under the next ones, which do not try it again.
        assert_eq!(said(Some((0, 1)), true, false), Some(format!("{missing} Сжать его не вышло. Чтобы попробовать ещё раз, нажми \"Подвести итог\".")));
        assert_eq!(said(None, false, true).as_deref(), Some("Из привязанных чатов вошло меньше обычного: не хватило места."));
        assert_eq!(said(Some((0, 1)), false, true), Some(format!("{missing} Из привязанных чатов вошло меньше обычного: не хватило места.")));
        let pictures = |missing| left_out(&entries, &request(missing, false), false, Some(NO_PICTURES));
        assert_eq!(pictures(None).as_deref(), Some(NO_PICTURES));
        assert_eq!(pictures(Some((0, 1))), Some(format!("{missing} {NO_PICTURES}")));
    }

    #[tokio::test]
    async fn only_a_preparation_longer_than_the_model_refuses_an_answer() {
        let (folder, chats, mut session) = linked_room();
        talk(&mut session, 100_000);
        session.room.as_mut().unwrap().prep.context = "x".repeat(40_000);
        // The compression has no room for its memory, and the newest entries still have some.
        let (request, _) = asked(&chats, &session, UNKNOWN, true, Err(Failure::refused(context::PREP_TOO_LARGE))).await;
        let request = request.unwrap();
        assert!(request.missing.is_some() && request.linked.is_empty() && total(&request) <= UNKNOWN.whole);
        session.room.as_mut().unwrap().prep.context = "x".repeat(60_000);
        for may_compress in [true, false] {
            let (request, _) = asked(&chats, &session, UNKNOWN, may_compress, Err(Failure::unavailable("OpenAI не ответила"))).await;
            assert_eq!(request, Err(Failure::refused(context::PREP_TOO_LARGE)));
        }
        drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[tokio::test]
    async fn beside_the_chats_a_long_memory_is_shortened_and_never_covers_less() {
        let (folder, chats, mut session) = linked_room();
        for index in 0..60 { session.add_utterance("user", &format!("{index}: {}", "слово ".repeat(25)), Instant::now()).unwrap(); }
        // The model retold more than it was asked for, and then the person linked a big chat.
        session.set_memory("п".repeat(10_000), 52).unwrap();
        session.compactor.set_listening(true);
        assert!(session.next_compaction(ProviderId::Claude, false, UNKNOWN.whole).is_none());
        let left = room_for_chats(&chats, session.room.as_ref().unwrap(), UNKNOWN).1;
        let job = session.next_compaction(ProviderId::Claude, false, left).unwrap();
        let (session, covered) = (Mutex::new(session), Mutex::new(Vec::new()));
        compress_job(&session, &job, |_, _| std::future::ready(Ok("к".repeat(5_000))),
            |session, saved| { covered.lock().unwrap().push(memory_of(session).through); saved }, || {}, || false).await.unwrap();
        assert_eq!(covered.into_inner().unwrap(), [52]);
        let mut session = session.into_inner().unwrap();
        assert_eq!(memory_of(&session).memory.len(), 10_000);
        session.finish_compaction(&job, Ok(()));
        assert!(session.next_compaction(ProviderId::Claude, false, left).is_none(), "больше сжимать нечего");
        drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_memory_of_a_phrase_that_the_request_has_not_is_not_for_it() {
        let (folder, _, mut session) = linked_room();
        let began = Instant::now();
        for index in 0..10 { session.add_utterance("user", &format!("Реплика {index}"), Instant::now()).unwrap(); }
        session.set_memory("Две реплики".into(), 2).unwrap();
        let asked = session.room.clone().unwrap();
        let taken = |session: &Mutex<RoomSession>| { let memory = saved_memory(session, &asked); (memory.memory, memory.through) };
        // While the request is made, the background compression goes on.
        session.set_memory("Четыре реплики".into(), 4).unwrap();
        let session = Mutex::new(session);
        assert_eq!(taken(&session), ("Четыре реплики".into(), 4));
        // Then a phrase comes above the entries the request has, and the next memory retells it in place of one of them.
        session.lock().unwrap().add_speech("system", "Ранняя фраза", "ru", began).unwrap();
        session.lock().unwrap().set_memory("Шесть реплик".into(), 6).unwrap();
        assert_eq!(taken(&session), ("Две реплики".into(), 2));
        // Nor is the memory of another room.
        session.lock().unwrap().create().unwrap();
        assert_eq!(taken(&session), ("Две реплики".into(), 2));
        drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_background_part_refused_as_too_long_goes_again_shorter() {
        let (folder, chats, mut session) = linked_room();
        talk(&mut session, 900_000);
        session.compactor.set_listening(true);
        let mut card = answering(Some(272_000)).providers.claude;
        let job = |session: &mut RoomSession, card: &ProviderState| {
            let budget = budget_of(card, 0);
            let left = room_for_chats(&chats, session.room.as_ref().unwrap(), budget).1;
            (session.next_compaction(ProviderId::Claude, false, left), budget.whole)
        };
        let (first, limit) = job(&mut session, &card);
        let first = first.unwrap();
        // An answer beside it met the same refusal, so the budget is less already.
        let model = card.selected_model.clone();
        for _ in 0..2 { assert!(shorten_requests(&mut card, model.as_deref(), 0, limit)); }
        session.compactor.finish(&first, Err(Failure::too_long()), Instant::now() - connection::PAUSES[0]);
        let (next, less) = job(&mut session, &card);
        assert_eq!((limit, less), (435_200, 217_600));
        assert!(next.unwrap().limits.request < first.limits.request / 2);
        drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_memory_made_without_the_chats_is_not_made_again_with_them() {
        let (folder, chats, mut session) = linked_room();
        for index in 0..60 { session.add_utterance("user", &format!("{index}: {}", "слово ".repeat(25)), Instant::now()).unwrap(); }
        for window in [None, Some(200_000)] {
            let budget = budget_of(&answering(window).providers.claude, 0);
            session.set_memory("п".repeat(context::memory_budget(budget.whole) / 2), 52).unwrap();
            session.compactor.set_listening(true);
            let left = room_for_chats(&chats, session.room.as_ref().unwrap(), budget).1;
            // The history after the memory is short: to start now is to start from the first entry.
            assert!(session.next_compaction(ProviderId::Claude, false, left).is_none(), "{window:?}: {left}");
        }
        drop(session);
        fs::remove_dir_all(folder).unwrap();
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
        session.lock().unwrap().finish_translation(&batch, Outcome::Failed(Failure::cancelled())).unwrap();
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
        session.lock().unwrap().finish_translation(&batch, Outcome::Failed(Failure::cancelled())).unwrap();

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
        let job = session.lock().unwrap().next_compaction(ProviderId::Claude, false, BUDGET).expect("история перешла порог");
        let answer = tokio::time::timeout(Duration::from_secs(1), turns.hold_for_answer(ProviderId::Claude)).await.expect("ответ не ждёт сжатия");
        assert!(!job.cancel.load(Ordering::Acquire), "ответ не отменяет сжатие");
        assert!(turns.try_compaction(ProviderId::Claude).is_none(), "второе сжатие не начинается");
        drop(answer);
        // A change of connection cancels the compression, waits for its end and starts no other.
        let change = tokio::spawn({ let turns = turns.clone(); async move { turns.hold(ProviderId::Claude).await } });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(job.cancel.load(Ordering::Acquire) && !change.is_finished());
        session.lock().unwrap().finish_compaction(&job, Err(Failure::cancelled()));
        drop(lane);
        let change = tokio::time::timeout(Duration::from_secs(1), change).await.expect("подключение меняется после сжатия").unwrap();
        assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, false, BUDGET).is_none(), "пока меняется подключение, сжатие не начинается");
        drop(change);
        assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, false, BUDGET).is_some());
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
        assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, false, BUDGET).is_none(), "пока ждёт кнопка, новое сжатие не начинается");
        drop(lane);
        let button = tokio::time::timeout(Duration::from_secs(1), waiting).await.expect("кнопка дождалась").unwrap().unwrap();
        assert!(turns.try_compaction(ProviderId::Claude).is_none(), "кнопка держит дорожку");
        // The end of the background job already woke the loop: that wake is used up first.
        let _ = tokio::time::timeout(Duration::from_millis(50), turns.compact.notified()).await;
        drop(button);
        tokio::time::timeout(Duration::from_secs(1), turns.compact.notified()).await.expect("конец кнопки будит фоновое сжатие");
        assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, false, BUDGET).is_some());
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
        assert_eq!(stopped.unwrap_err(), Failure::cancelled());
        drop(lane);
        assert!(session.lock().unwrap().next_compaction(ProviderId::Claude, false, BUDGET).is_some(), "отменённая кнопка не держит сжатие");
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn an_antigravity_compression_gives_way_to_an_answer() {
        let (directory, session, turns) = long_room();
        let lane = turns.try_compaction(ProviderId::Antigravity).expect("сервис свободен");
        let job = session.lock().unwrap().next_compaction(ProviderId::Antigravity, true, BUDGET).unwrap();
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
    async fn a_service_of_ones_own_computer_takes_one_request_at_a_time() {
        for (provider, alone) in [(ProviderId::Api(1), true), (ProviderId::Api(2), false)] {
            let (directory, session, turns) = long_room();
            turns.add(provider, alone);
            let (lane, job) = turns.background_job(provider, BUDGET, || true).expect("история перешла порог");
            assert_eq!((job.alone, turns.try_translation(provider).is_none()), (alone, alone), "перевод рядом со сжатием");
            let answer = tokio::spawn({ let turns = turns.clone(); async move { turns.hold_for_answer(provider).await } });
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!((job.cancel.load(Ordering::Acquire), answer.is_finished()), (alone, !alone), "ответ рядом со сжатием");
            session.lock().unwrap().finish_compaction(&job, Err(Failure::cancelled()));
            drop(lane);
            let answer = tokio::time::timeout(Duration::from_secs(1), answer).await.expect("ответ получил сервис").unwrap();
            // The button waits for a compression beside it only where there may be one.
            let button = turns.await_compaction(provider, || false).await.unwrap();
            assert_eq!(button.lane.is_none(), alone);
            drop(button); drop(answer);
            {
                let mut room = session.lock().unwrap();
                let id = room.room.as_ref().unwrap().id.clone();
                room.set_translate(&id, true).unwrap();
                room.add_speech("system", "How are you?", "en", Instant::now()).unwrap();
            }
            assert_eq!(turns.background_job(provider, BUDGET, || true).is_none(), alone, "перевод идёт раньше сжатия");
            // Another address is another way to take requests, but a request on its way keeps its turn.
            let gate = turns.try_translation(provider).expect("сервис свободен");
            turns.add(provider, !alone);
            assert_eq!((turns.alone(provider), turns.try_translation(provider).is_none()), (!alone, true));
            drop(gate); drop(turns); drop(session);
            fs::remove_dir_all(directory).unwrap();
        }
    }

    #[tokio::test]
    async fn what_comes_for_a_removed_connection_changes_nothing() {
        let (directory, session, turns) = long_room();
        let (gone, now) = (ProviderId::Api(3), Instant::now());
        let (mut view, mut links) = (super::close_tests::connected(), Links::default());
        turns.add(gone, false);
        let wake = turns.check_wake(gone);
        let check = links.of(gone).check_started(false);
        let (lane, job) = turns.background_job(gone, BUDGET, || true).expect("история перешла порог");
        turns.remove(gone);
        links.forget(gone);
        view.providers.remove(gone);
        view.settings.connections.clear();
        tokio::time::timeout(Duration::from_secs(1), wake.notified()).await.expect("проверки в фоне кончаются сразу");
        assert!(!turns.knows(gone) && check.cancel.load(Ordering::Acquire));
        apply_links(&mut session.lock().unwrap(), &mut view, &mut links);
        let before = serde_json::to_value(&view).unwrap();
        // All that was on its way ends only now.
        assert!(!links.of(gone).check_done(&check, Ok(()), now));
        links.of(gone).request_done(Err(&Failure::signed_out("Сервис не принял ключ")), now);
        let model = providers::ModelOption { id: "chat".into(), name: "Chat".into(), context_window: Some(64_000), pictures: None };
        show_catalog(view.providers.of_mut(gone), Catalog { connected: true, selected: Some("chat".into()), models: vec![model], ..Default::default() });
        learn_density(view.providers.of_mut(gone), Some("chat"), 100_000, &serde_json::json!({"input_tokens": 90_000}));
        session.lock().unwrap().finish_compaction(&job, Err(Failure::cancelled()));
        drop(lane);
        assert!(!apply_links(&mut session.lock().unwrap(), &mut view, &mut links));
        assert_eq!(serde_json::to_value(&view).unwrap(), before);
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn a_compression_loop_with_nothing_to_do_does_not_wake_itself() {
        let (directory, session, turns) = long_room();
        session.lock().unwrap().compactor.set_listening(false);
        assert!(turns.background_job(ProviderId::Claude, BUDGET, || true).is_none(), "без расшифровки сжатия нет");
        // The loop asks after every wake: an empty try that woke it would bring it back at once, without end.
        assert!(tokio::time::timeout(Duration::from_millis(100), turns.compact.notified()).await.is_err(), "пустая попытка не будит сжатие");
        assert!(tokio::time::timeout(Duration::from_millis(100), turns.translate.notified()).await.is_err(), "пустая попытка не будит перевод");
        assert!(turns.try_compaction(ProviderId::Claude).is_some(), "дорожка снова свободна");
        let _ = tokio::time::timeout(Duration::from_millis(50), turns.compact.notified()).await;
        session.lock().unwrap().compactor.set_listening(true);
        let (lane, job) = turns.background_job(ProviderId::Claude, BUDGET, || true).expect("история перешла порог");
        session.lock().unwrap().finish_compaction(&job, Ok(()));
        drop(lane);
        tokio::time::timeout(Duration::from_secs(1), turns.compact.notified()).await.expect("конец сжатия будит цикл");
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn a_part_of_a_compression_leaves_its_sizes_in_the_journal_and_no_text() {
        let (directory, session, turns) = long_room();
        let job = session.lock().unwrap().next_compaction(ProviderId::Claude, false, 30_000).expect("история перешла порог");
        let written = Mutex::new(Vec::new());
        let took = Duration::from_millis(58_140);
        let _ = compress_job(&session, &job, |chunk, _| {
            let mut written = written.lock().unwrap();
            let reply = if written.is_empty() { Ok("Тайна".repeat(100)) } else { Err(Failure::unavailable("Нет связи с Claude").with_code("529")) };
            written.push((part_details(ProviderId::Claude, &chunk, took, &reply), chunk));
            std::future::ready(reply)
        }, |_, saved| saved, || {}, || false).await;
        let written = written.into_inner().unwrap();
        let line = |index: usize| written[index].0.iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>().join(" ");
        let (first, second) = (&written[0].1, &written[1].1);
        assert_eq!(line(0), format!("сервис=claude часть=1 реплики=0-{} запрос={}Б пересказ=1000Б предел={}Б длительность={}",
            first.to_entry - 1, first.prompt.len(), job.limits.taken(), journal::seconds(took)));
        assert_eq!(line(1), format!("сервис=claude часть=2 реплики={}-{} запрос={}Б пересказ=нет предел={}Б длительность={} код=529 ошибка=Нет связи с Claude",
            second.from_entry, second.to_entry - 1, second.prompt.len(), job.limits.taken(), journal::seconds(took)));
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn a_compression_sends_no_new_part_once_listening_stops() {
        let (directory, session, turns) = long_room();
        // A smaller window: the beginning of the room takes several parts.
        let job = session.lock().unwrap().next_compaction(ProviderId::Claude, false, 30_000).expect("история перешла порог");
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
        assert_eq!(result.unwrap_err(), Failure::cancelled());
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
        assert!(session.lock().unwrap().next_compaction(ProviderId::Antigravity, true, BUDGET).is_none());
        let reply = format!("{{\"{}\":\"Как дела?\"}}", batch.ids[0]);
        session.lock().unwrap().finish_translation(&batch, Outcome::Reply(reply)).unwrap();
        // The translation loop finds nothing more to send and gives the service back.
        let gate = turns.try_translation(ProviderId::Antigravity).expect("сервис свободен");
        assert!(session.lock().unwrap().next_translation(ProviderId::Antigravity).is_none());
        turns.translation_idle(ProviderId::Antigravity, gate);
        tokio::time::timeout(Duration::from_secs(1), turns.compact.notified()).await.expect("сжатие получает очередь без новой фразы");
        assert!(turns.background_job(ProviderId::Antigravity, BUDGET, || true).is_some(), "и начинается");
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
        assert!(turns.background_job(ProviderId::Antigravity, BUDGET, || true).is_none(), "пока перевод ждёт, сжатия нет");
        tokio::time::timeout(Duration::from_secs(1), turns.translate.notified()).await.expect("перевод получает сервис");
        // A translation that cannot go is not woken: the two loops would wake each other without end.
        session.lock().unwrap().translator.pause(ProviderId::Antigravity);
        assert!(turns.background_job(ProviderId::Antigravity, BUDGET, || true).is_none());
        assert!(tokio::time::timeout(Duration::from_millis(100), turns.translate.notified()).await.is_err(), "перевод на паузе не будят");
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn translation_waits_for_the_chosen_service_and_goes_on_when_it_works() {
        let folder = std::env::temp_dir().join(format!("sobesednik-wait-{:032x}", rand::random::<u128>()));
        let mut session = RoomSession::new(rooms::RoomStore::open(folder.clone()).unwrap());
        session.create().unwrap();
        let room_id = session.room.as_ref().unwrap().id.clone();
        session.set_translate(&room_id, true).unwrap();
        let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
        view.settings.provider = "claude".into();
        let card = ProviderState { connected: true, budget_confirmed: true, selected_model: Some("m".into()),
            models: vec![UiModel { id: "m".into(), name: "M".into(), ..Default::default() }], ..Default::default() };
        view.providers.claude = card.clone();
        view.providers.antigravity = card;
        let mut links = Links::default();
        assert!(!apply_links(&mut session, &mut view, &mut links));
        session.add_speech("system", "Hello", "en", Instant::now()).unwrap();
        assert_eq!((view.providers.claude.phase, session.translator.ready(ProviderId::Claude)), (Phase::Checking, false), "сервис ещё не проверен");
        // The first check went well: the loops are woken once.
        let check = links.of(ProviderId::Claude).check_started(false);
        links.of(ProviderId::Claude).check_done(&check, Ok(()), Instant::now());
        assert!(apply_links(&mut session, &mut view, &mut links));
        assert_eq!((view.providers.claude.phase, session.translator.ready(ProviderId::Claude)), (Phase::Working, true));
        assert!(!apply_links(&mut session, &mut view, &mut links));
        // Three tries in a row fail: the phrases of the first two pauses wait, then they are missed.
        for (missed, waiting) in [(0, true), (0, true), (1, false)] {
            links.of(ProviderId::Claude).request_done(Err(&Failure::unavailable("Нет связи с Claude")), Instant::now());
            assert!(!apply_links(&mut session, &mut view, &mut links));
            assert_eq!(view.providers.claude.status, "Нет связи с Claude");
            assert_eq!(view.translation, TranslationView { waiting: Some("Перевод ждёт: Claude Code не отвечает".into()), missed, ..Default::default() });
            assert_eq!(session.translator.waiting(), waiting);
            let check = links.of(ProviderId::Claude).check_started(false);
            links.of(ProviderId::Claude).check_done(&check, Ok(()), Instant::now());
            assert!(apply_links(&mut session, &mut view, &mut links));
        }
        // Another service that is not checked yet, then the one that works again.
        view.settings.provider = "antigravity".into();
        assert!(!apply_links(&mut session, &mut view, &mut links));
        assert!(!session.translator.ready(ProviderId::Antigravity));
        view.settings.provider = "claude".into();
        assert!(apply_links(&mut session, &mut view, &mut links));
        // A new sign-in asks about the limit again: translation waits for the word of the person and goes on by itself.
        view.providers.claude.budget_confirmed = false;
        assert!(!apply_links(&mut session, &mut view, &mut links));
        assert_eq!((view.translation.waiting.as_deref(), view.translation.stopped.as_deref()), (Some("Перевод ждёт: осталось проверить доплату"), None));
        view.providers.claude.budget_confirmed = true;
        assert!(apply_links(&mut session, &mut view, &mut links));
        // A model of its own lets translation go when the model for answers is gone.
        view.providers.claude.selected_model = None;
        assert!(!apply_links(&mut session, &mut view, &mut links));
        assert_eq!(view.translation.waiting.as_deref(), Some("Перевод ждёт: выбери модель"));
        view.settings.claude_translation_model = Some("m".into());
        assert!(apply_links(&mut session, &mut view, &mut links));
        assert_eq!(view.translation.waiting, None);
        drop(session); fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_connection_shows_on_its_own_card_and_holds_translation_like_a_subscription() {
        let folder = std::env::temp_dir().join(format!("wwt-key-{:032x}", rand::random::<u128>()));
        let mut session = RoomSession::new(rooms::RoomStore::open(folder.clone()).unwrap());
        session.create().unwrap();
        let room_id = session.room.as_ref().unwrap().id.clone();
        session.set_translate(&room_id, true).unwrap();
        let (ours, mut view, mut links) = (ProviderId::Api(3), super::close_tests::connected(), Links::default());
        let refusal = Failure { said: Some("Invalid API key".into()), ..Failure::signed_out("Сервис не принял ключ") };
        links.of(ours).request_done(Err(&refusal), Instant::now());
        assert!(!apply_links(&mut session, &mut view, &mut links));
        let card = view.providers.of(ours);
        assert_eq!((card.phase, card.status.as_str()), (Phase::SignedOut, "Сервис не принял ключ. Ответ сервиса: Invalid API key"));
        assert_eq!(view.translation.waiting.as_deref(), Some("Перевод ждёт: DeepSeek не принимает ключ"));
        // The person has the key tried once more, and the service takes it.
        let check = links.of(ours).check_started(true);
        links.of(ours).check_done(&check, Ok(()), Instant::now());
        assert!(apply_links(&mut session, &mut view, &mut links));
        assert_eq!((view.providers.of(ours).phase, view.translation.waiting.as_deref()), (Phase::Working, None));
        drop(session); fs::remove_dir_all(folder).unwrap();
    }

    /// A talk with translation on. Claude answers; Claude and Antigravity work.
    struct Talk { folder: PathBuf, session: Arc<Mutex<RoomSession>>, turns: Turns, view: Mutex<AppState>, links: Mutex<Links>, room_id: String }
    impl Talk {
        fn new() -> Self {
            let folder = std::env::temp_dir().join(format!("sobesednik-talk-{:032x}", rand::random::<u128>()));
            let mut session = RoomSession::new(rooms::RoomStore::open(folder.clone()).unwrap());
            session.create().unwrap();
            let room_id = session.room.as_ref().unwrap().id.clone();
            session.set_translate(&room_id, true).unwrap();
            let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
            view.settings.provider = "claude".into();
            let card = |models: &[&str]| ProviderState { connected: true, budget_confirmed: true, selected_model: Some(models[0].to_string()),
                models: models.iter().map(|id| UiModel { id: id.to_string(), name: id.to_string(), ..Default::default() }).collect(), ..Default::default() };
            view.settings.claude_model = Some("sonnet".into());
            view.providers.claude = card(&["sonnet", "opus"]);
            view.settings.antigravity_model = Some("gemini".into());
            view.providers.antigravity = card(&["gemini"]);
            let mut links = Links::default();
            for provider in [ProviderId::Claude, ProviderId::Antigravity] {
                let check = links.of(provider).check_started(false);
                links.of(provider).check_done(&check, Ok(()), Instant::now());
            }
            let session = Arc::new(Mutex::new(session));
            let talk = Self { folder, turns: Turns::new(session.clone()), session, view: Mutex::new(view), links: Mutex::new(links), room_id };
            talk.show();
            talk
        }
        /// As `show_links`: true wakes translation and background compression.
        fn show(&self) -> bool {
            apply_links(&mut self.session.lock().unwrap(), &mut self.view.lock().unwrap(), &mut self.links.lock().unwrap())
        }
        fn settings(&self) -> Settings { self.view.lock().unwrap().settings.clone() }
        /// A choice as the window makes it. True as in `show`.
        fn choose(&self, put: impl FnOnce(&mut AppState) -> Result<(), String>) -> bool {
            let before = self.settings();
            put(&mut self.view.lock().unwrap()).unwrap();
            let now = self.settings();
            self.turns.leave(&before, &now);
            lift_stops(&mut self.session.lock().unwrap(), &before, &now);
            self.show()
        }
        /// The history is past the threshold of background compression, and listening is on.
        fn grow_long(&self) {
            let mut session = self.session.lock().unwrap();
            // Every phrase is saved with the whole room, so a few long ones are quicker. The last ones are never compressed.
            for index in 0..20 { session.add_utterance("user", &format!("{index}: {}", "слово ".repeat(if index < 10 { 500 } else { 5 })), Instant::now()).unwrap(); }
            session.compactor.set_listening(true);
        }
        /// The id of a phrase said now.
        fn say(&self, text: &str) -> String {
            let mut session = self.session.lock().unwrap();
            session.add_speech("system", text, "en", Instant::now()).unwrap();
            session.conversation.entries().last().unwrap().id.clone()
        }
        /// As the loop of translation takes the next request.
        fn next(&self, provider: ProviderId) -> Option<translation::Batch> {
            next_translation(&mut self.session.lock().unwrap(), &self.view, provider)
        }
        fn end(self) {
            let Self { folder, session, turns, .. } = self;
            drop(turns); drop(session);
            fs::remove_dir_all(folder).unwrap();
        }
    }

    #[test]
    fn nobody_chosen_during_a_translation_leaves_the_phrase_missed() {
        let talk = Talk::new();
        talk.say("How are you?");
        let batch = talk.next(ProviderId::Claude).expect("фраза ждёт перевода");
        assert!(!talk.choose(|view| put_service(view, None, None)));
        assert!(batch.cancel.load(Ordering::Acquire), "идущий перевод отменён");
        talk.session.lock().unwrap().finish_translation(&batch, Outcome::Failed(Failure::cancelled())).unwrap();
        assert!(!talk.show());
        assert_eq!(talk.view.lock().unwrap().translation, TranslationView { missed: 1, ..Default::default() });
        // A phrase said now is missed too, and «Перевести» has nothing to send with.
        talk.say("What time is it?");
        talk.session.lock().unwrap().translate_missed(&talk.room_id).unwrap();
        assert!(!talk.show());
        assert_eq!(talk.view.lock().unwrap().translation, TranslationView { missed: 2, ..Default::default() });
        assert!(!talk.session.lock().unwrap().translator.waiting());
        assert!(talk.next(ProviderId::Claude).is_none());
        // The service is chosen again: new phrases go, the missed ones wait for the button.
        talk.view.lock().unwrap().settings.only_transcription = false;
        assert!(talk.show());
        let phrase = talk.say("See you tomorrow");
        assert_eq!(talk.next(ProviderId::Claude).expect("новая фраза уходит").ids, [phrase]);
        talk.end();
    }

    #[test]
    fn a_request_never_goes_to_a_service_that_is_no_longer_chosen() {
        // The loop looked at the choice, then another one was made and `leave` found nothing to cancel.
        for put in [|view: &mut AppState| put_service(view, Some(ProviderId::Antigravity), None), |view: &mut AppState| put_translator(view, Some(ProviderId::Antigravity))] {
            let talk = Talk::new();
            let phrase = talk.say("How are you?");
            talk.choose(put);
            assert!(talk.next(ProviderId::Claude).is_none(), "его отмену уже никто не поставит");
            assert_eq!(talk.next(ProviderId::Antigravity).expect("фразу берёт новый сервис").ids, [phrase]);
            talk.end();
        }
    }

    #[test]
    fn phrases_of_a_service_that_is_left_go_to_the_next_one() {
        let talk = Talk::new();
        talk.say("How are you?");
        let batch = talk.next(ProviderId::Claude).expect("фраза ждёт перевода");
        // Claude is silent, and the person turns to Antigravity.
        talk.choose(|view| put_service(view, Some(ProviderId::Antigravity), None));
        assert!(batch.cancel.load(Ordering::Acquire), "молчащий сервис больше не ждут");
        talk.session.lock().unwrap().finish_translation(&batch, Outcome::Failed(Failure::cancelled())).unwrap();
        talk.show();
        let next = talk.next(ProviderId::Antigravity).expect("фразу берёт новый сервис");
        assert_eq!((next.ids, next.provider), (batch.ids.clone(), ProviderId::Antigravity));
        talk.end();
    }

    #[test]
    fn a_choice_stops_only_the_work_it_takes_away() {
        use ProviderId::{Antigravity, Chatgpt, Claude};
        type Put = fn(&mut AppState) -> Result<(), String>;
        // Who translates, the choice, whether it stops the translation, whether it stops the compression of Claude.
        let choices: [(&str, Option<ProviderId>, Put, bool, bool); 8] = [
            ("отвечает и переводит другой", None, |view| put_service(view, Some(Antigravity), None), true, true),
            ("отвечать и переводить некому", None, |view| put_service(view, None, None), true, true),
            ("отвечает другой, переводит отдельный", Some(Antigravity), |view| put_service(view, Some(Chatgpt), None), false, true),
            ("отвечать некому, переводит отдельный", Some(Antigravity), |view| put_service(view, None, None), false, true),
            ("отдельный теперь и отвечает", Some(Antigravity), |view| put_service(view, Some(Antigravity), None), false, true),
            ("переводит другой", None, |view| put_translator(view, Some(Antigravity)), true, false),
            ("переводит снова отвечающий", Some(Antigravity), |view| put_translator(view, None), true, false),
            ("отвечающий выбран и для перевода", None, |view| put_translator(view, Some(Claude)), false, false),
        ];
        for (name, translator, put, translation, compression) in choices {
            let talk = Talk::new();
            talk.grow_long();
            talk.choose(|view| put_translator(view, translator));
            talk.say("How are you?");
            let batch = talk.next(translator.unwrap_or(Claude)).expect("фраза ждёт перевода");
            let (lane, job) = talk.turns.background_job(Claude, BUDGET, || true).expect("история перешла порог");
            talk.choose(put);
            assert_eq!([&batch.cancel, &job.cancel].map(|cancel| cancel.load(Ordering::Acquire)), [translation, compression], "{name}");
            drop(lane);
            talk.end();
        }
    }

    #[tokio::test]
    async fn an_answer_leaves_the_translation_of_another_service_alone() {
        let talk = Talk::new();
        talk.choose(|view| put_translator(view, Some(ProviderId::Antigravity)));
        talk.say("How are you?");
        let gate = talk.turns.try_translation(ProviderId::Antigravity).unwrap();
        let batch = talk.next(ProviderId::Antigravity).expect("переводит отдельный сервис");
        let answer = tokio::time::timeout(Duration::from_secs(1), talk.turns.hold_for_answer(ProviderId::Claude)).await.expect("ответ не ждёт чужого перевода");
        assert!(!batch.cancel.load(Ordering::Acquire), "и не отменяет его");
        let reply = format!("{{\"{}\":\"Как дела?\"}}", batch.ids[0]);
        talk.session.lock().unwrap().finish_translation(&batch, Outcome::Reply(reply)).unwrap();
        drop(gate);
        // The answer is still written, and the next phrase goes.
        let phrase = talk.say("What time is it?");
        let _gate = talk.turns.try_translation(ProviderId::Antigravity).expect("сервис перевода свободен");
        assert_eq!(talk.next(ProviderId::Antigravity).expect("фраза не ждёт конца ответа").ids, [phrase]);
        drop(answer);
        talk.end();
    }

    #[tokio::test]
    async fn another_translator_takes_the_phrases_during_an_answer() {
        let talk = Talk::new();
        let phrase = talk.say("How are you?");
        let gate = talk.turns.try_translation(ProviderId::Claude).unwrap();
        let batch = talk.next(ProviderId::Claude).expect("фраза ждёт перевода");
        let answer = tokio::spawn({ let turns = talk.turns.clone(); async move { turns.hold_for_answer(ProviderId::Claude).await } });
        tokio::time::sleep(Duration::from_millis(50)).await;
        talk.choose(|view| put_translator(view, Some(ProviderId::Antigravity)));
        drop(gate);
        talk.session.lock().unwrap().finish_translation(&batch, Outcome::Failed(Failure::cancelled())).unwrap();
        let answer = tokio::time::timeout(Duration::from_secs(1), answer).await.expect("Claude отвечает").unwrap();
        talk.show();
        let _gate = talk.turns.try_translation(ProviderId::Antigravity).expect("сервис перевода свободен");
        assert_eq!(talk.next(ProviderId::Antigravity).expect("фраза не ждёт конца ответа").ids, [phrase]);
        drop(answer);
        talk.end();
    }

    #[test]
    fn phrases_wait_for_a_choice_once_the_translator_is_gone() {
        let talk = Talk::new();
        talk.choose(|view| put_translator(view, Some(ProviderId::Antigravity)));
        talk.say("How are you?");
        let batch = talk.next(ProviderId::Antigravity).expect("фраза ждёт перевода");
        // As `Settings::forget_gone` leaves it.
        assert!(!talk.choose(|view| { view.settings.translation_provider = Some("nobody".into()); Ok(()) }));
        assert!(batch.cancel.load(Ordering::Acquire));
        talk.session.lock().unwrap().finish_translation(&batch, Outcome::Failed(Failure::cancelled())).unwrap();
        // Claude works, but it was not asked to translate: it gets nothing by itself, by "Продолжить" or by "Перевести".
        talk.say("What time is it?");
        talk.session.lock().unwrap().resume_translation(&talk.room_id).unwrap();
        talk.session.lock().unwrap().translate_missed(&talk.room_id).unwrap();
        talk.show();
        assert_eq!([ProviderId::Claude, ProviderId::Antigravity].map(|provider| talk.next(provider).is_none()), [true; 2]);
        assert_eq!(talk.view.lock().unwrap().translation, TranslationView { missed: 2, ..Default::default() });
        // The person chooses: new phrases go, the missed ones wait for the button.
        assert!(talk.choose(|view| put_translator(view, None)));
        let phrase = talk.say("See you tomorrow");
        assert_eq!(talk.next(ProviderId::Claude).expect("новая фраза уходит").ids, [phrase]);
        talk.end();
    }

    #[test]
    fn a_translator_of_its_own_works_while_nobody_answers() {
        let talk = Talk::new();
        talk.choose(|view| put_service(view, None, None));
        assert!(talk.choose(|view| put_translator(view, Some(ProviderId::Antigravity))), "перевод больше не ждёт");
        let phrase = talk.say("How are you?");
        assert!(talk.next(ProviderId::Claude).is_none());
        assert_eq!(talk.next(ProviderId::Antigravity).expect("переводит отдельный сервис").ids, [phrase]);
        assert!(compaction_service(&talk.view.lock().unwrap()).is_none(), "сжимать историю не для кого");
        talk.end();
    }

    #[test]
    fn translation_waits_for_its_own_service_and_not_for_the_one_that_answers() {
        let talk = Talk::new();
        talk.choose(|view| put_translator(view, Some(ProviderId::Antigravity)));
        let is_silent = |provider| talk.links.lock().unwrap().of(provider).request_done(Err(&Failure::unavailable("Нет связи")), Instant::now());
        let works = |provider| {
            let mut links = talk.links.lock().unwrap();
            let check = links.of(provider).check_started(false);
            links.of(provider).check_done(&check, Ok(()), Instant::now());
        };
        let waiting = || talk.view.lock().unwrap().translation.waiting.clone();
        is_silent(ProviderId::Claude);
        assert_eq!((talk.show(), waiting()), (false, None));
        talk.say("How are you?");
        assert!(talk.session.lock().unwrap().translator.ready(ProviderId::Antigravity));
        // Its compression has waited for Claude, and nobody else would wake it.
        works(ProviderId::Claude);
        assert_eq!([talk.show(), talk.show()], [true, false]);
        is_silent(ProviderId::Antigravity);
        assert_eq!((talk.show(), waiting().as_deref()), (false, Some("Перевод ждёт: Antigravity не отвечает")));
        works(ProviderId::Antigravity);
        assert_eq!((talk.show(), waiting()), (true, None));
        talk.end();
    }

    #[tokio::test]
    async fn a_compression_waits_only_for_a_translation_in_its_own_service() {
        let talk = Talk::new();
        talk.grow_long();
        // Antigravity takes one request at a time. It answers, and Claude translates.
        talk.choose(|view| put_service(view, Some(ProviderId::Antigravity), None));
        talk.choose(|view| put_translator(view, Some(ProviderId::Claude)));
        talk.say("How are you?");
        let compress = || talk.turns.background_job(ProviderId::Antigravity, BUDGET, || true);
        let (lane, job) = compress().expect("фраза ждёт другой сервис");
        assert!(talk.session.lock().unwrap().compaction_may_go_on(&job));
        // From now on Antigravity translates too: the next part of the history waits for the phrase.
        talk.choose(|view| put_translator(view, None));
        assert!(!talk.session.lock().unwrap().compaction_may_go_on(&job));
        talk.session.lock().unwrap().finish_compaction(&job, Ok(()));
        drop(lane);
        assert!(compress().is_none());
        // With another translator an empty try wakes nobody: the phrase waits for Claude, busy with a check, and the
        // two loops would bring each other back without end.
        talk.choose(|view| put_translator(view, Some(ProviderId::Claude)));
        talk.session.lock().unwrap().compactor.set_listening(false);
        let _ = tokio::time::timeout(Duration::from_millis(50), talk.turns.translate.notified()).await;
        assert!(compress().is_none());
        assert!(tokio::time::timeout(Duration::from_millis(100), talk.turns.translate.notified()).await.is_err());
        talk.end();
    }

    #[test]
    fn a_stop_goes_only_with_its_own_service_and_its_models() {
        let talk = Talk::new();
        talk.grow_long();
        talk.choose(|view| put_translator(view, Some(ProviderId::Antigravity)));
        let before = talk.settings();
        // What changes, whether translation goes on, whether compression does.
        let changes: [(&str, fn(&mut Settings), bool, bool); 8] = [
            ("модель того, кто отвечает", |settings| settings.claude_model = Some("opus".into()), false, true),
            ("отвечает другой", |settings| settings.provider = "chatgpt".into(), false, true),
            ("отвечать некому", |settings| settings.only_transcription = true, false, true),
            ("модель для перевода", |settings| settings.antigravity_translation_model = Some("flash".into()), true, false),
            ("модель того, кто переводит", |settings| settings.antigravity_model = Some("gemini-pro".into()), true, false),
            ("переводит тот, кто отвечает", |settings| settings.translation_provider = None, true, false),
            ("переводчика отключили", |settings| settings.translation_provider = Some("nobody".into()), true, false),
            ("модель третьего сервиса", |settings| settings.chatgpt_model = Some("gpt".into()), false, false),
        ];
        for (name, change, translation, compression) in changes {
            talk.say("How are you?");
            let batch = talk.next(ProviderId::Antigravity).expect("новая фраза уходит");
            let (lane, job) = talk.turns.background_job(ProviderId::Claude, BUDGET, || true).expect("история перешла порог");
            drop(lane);
            let mut session = talk.session.lock().unwrap();
            session.finish_translation(&batch, Outcome::Failed(Failure::refused("Кончились деньги на счёте"))).unwrap();
            session.finish_compaction(&job, Err(Failure::refused("Лимит исчерпан")));
            let mut now = before.clone();
            change(&mut now);
            lift_stops(&mut session, &before, &now);
            assert_eq!([session.translation_view().stopped.is_none(), session.compaction_view().is_none()], [translation, compression], "{name}");
            session.translator.resume();
            session.compactor.start_anew();
        }
        talk.end();
    }

    #[test]
    fn only_a_change_of_the_model_in_use_lifts_the_stops() {
        let talk = Talk::new();
        talk.grow_long();
        let changes: [(&str, fn(&mut Settings)); 4] = [
            ("другая модель для ответов", |settings| settings.claude_model = Some("opus".into())),
            ("другая модель для перевода", |settings| settings.claude_translation_model = Some("haiku".into())),
            ("другой сервис", |settings| settings.provider = "antigravity".into()),
            ("никто", |settings| settings.only_transcription = true),
        ];
        let before = talk.view.lock().unwrap().settings.clone();
        for (index, (name, change)) in changes.into_iter().enumerate() {
            // Claude refuses a translation and a background compression: both stop, and the phrase is missed.
            talk.say(&format!("Phrase {index}"));
            let batch = talk.next(ProviderId::Claude).expect("новая фраза уходит");
            let (lane, job) = talk.turns.background_job(ProviderId::Claude, BUDGET, || true).expect("история перешла порог");
            drop(lane);
            let mut session = talk.session.lock().unwrap();
            session.finish_translation(&batch, Outcome::Failed(Failure::refused("Лимит исчерпан"))).unwrap();
            session.finish_compaction(&job, Err(Failure::refused("Лимит исчерпан")));
            let mut other = before.clone();
            other.antigravity_model = Some("gemini-pro".into());
            lift_stops(&mut session, &before, &other);
            assert_eq!(session.translation_view().stopped.as_deref(), Some("Перевод остановлен: Лимит исчерпан"), "модель невыбранного сервиса ничего не снимает");
            assert_eq!(session.compaction_view().as_deref(), Some("Сжатие заранее остановлено: Лимит исчерпан"));
            let mut now = before.clone();
            change(&mut now);
            lift_stops(&mut session, &before, &now);
            assert_eq!(session.translation_view(), TranslationView { missed: index + 1, ..Default::default() }, "{name}: старая фраза ждёт «Перевести»");
            assert_eq!(session.compaction_view(), None, "{name}");
        }
        talk.end();
    }

    #[tokio::test]
    async fn a_service_that_is_left_stops_its_compression_and_gets_no_new_one() {
        let (directory, session, turns) = long_room();
        let (lane, job) = turns.background_job(ProviderId::Claude, BUDGET, || true).expect("история перешла порог");
        let answers = |provider: ProviderId| Settings { provider: provider.code(), ..Settings::defaults(Path::new("C:/test")) };
        turns.leave(&answers(ProviderId::Antigravity), &answers(ProviderId::Claude));
        assert!(!job.cancel.load(Ordering::Acquire), "чужое сжатие идёт дальше");
        turns.leave(&answers(ProviderId::Claude), &answers(ProviderId::Antigravity));
        assert!(job.cancel.load(Ordering::Acquire));
        session.lock().unwrap().finish_compaction(&job, Err(Failure::cancelled()));
        drop(lane);
        assert!(turns.background_job(ProviderId::Claude, BUDGET, || false).is_none());
        assert!(turns.try_compaction(ProviderId::Claude).is_some(), "дорожка свободна");
        assert!(turns.background_job(ProviderId::Claude, BUDGET, || true).is_some(), "сервис выбран снова: сжатие начинается");
        drop(turns); drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn a_check_in_the_background_takes_only_a_free_service_and_wakes_the_rest() {
        let (folder, session, turns) = long_room();
        let compressing = turns.try_compaction(ProviderId::Claude).unwrap();
        assert!(turns.try_check(ProviderId::Claude).is_none(), "сжатие не отменяется");
        assert!(turns.try_check(ProviderId::Chatgpt).is_some(), "другой сервис свободен");
        drop(compressing);
        turns.translate.notified().await; turns.compact.notified().await;
        let check = turns.try_check(ProviderId::Claude).unwrap();
        assert!(turns.try_translation(ProviderId::Claude).is_none());
        drop(check);
        let wait = Duration::from_millis(200);
        tokio::time::timeout(wait, turns.translate.notified()).await.expect("перевод разбужен");
        tokio::time::timeout(wait, turns.compact.notified()).await.expect("сжатие разбужено");
        drop(turns); drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[tokio::test]
    async fn an_answer_cancels_a_check_of_a_working_service() {
        let (folder, session, turns) = long_room();
        let links = Mutex::new(Links::default());
        let check = links.lock().unwrap().of(ProviderId::Claude).check_started(false);
        let quiet = turns.try_check(ProviderId::Claude).unwrap();
        let background = tokio::spawn(async move {
            while !check.cancel.load(Ordering::Acquire) { tokio::time::sleep(Duration::from_millis(5)).await; }
            drop(quiet);
        });
        let own = AtomicU64::new(0);
        let turn = turn_for_answer(&turns, &links, ProviderId::Claude, || Phase::Working, || async { own.fetch_add(1, Ordering::AcqRel); }, || false);
        let (hold, phase) = tokio::time::timeout(Duration::from_secs(2), turn).await.expect("ответ не ждёт проверку").unwrap();
        assert_eq!((phase, own.load(Ordering::Acquire)), (Phase::Working, 0));
        background.await.unwrap();
        drop(hold); drop(turns); drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[tokio::test]
    async fn the_answer_button_starts_the_pauses_anew_while_the_service_works() {
        let (folder, session, turns) = long_room();
        let links = Mutex::new(Links::default());
        let (now, silent) = (Instant::now(), Failure::unavailable("Нет связи с Claude"));
        // Without a network the requests fail and the checks between them pass: the pauses grow.
        for _ in 0..3 {
            let mut links = links.lock().unwrap();
            let link = links.of(ProviderId::Claude);
            link.request_done(Err(&silent), now);
            let check = link.check_started(false);
            link.check_done(&check, Ok(()), now);
        }
        drop(turn_for_answer(&turns, &links, ProviderId::Claude, || Phase::Working, || async {}, || false).await.unwrap());
        links.lock().unwrap().of(ProviderId::Claude).request_done(Err(&silent), now);
        assert_eq!(links.lock().unwrap().of(ProviderId::Claude).due(), Some(now + connection::PAUSES[0]));
        drop(turns); drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[tokio::test]
    async fn an_answer_waits_for_the_check_on_its_way_and_starts_no_other() {
        let (folder, session, turns) = long_room();
        let links = Arc::new(Mutex::new(Links::default()));
        let check = links.lock().unwrap().of(ProviderId::Claude).check_started(false);
        let quiet = turns.try_check(ProviderId::Claude).unwrap();
        tokio::spawn({ let links = links.clone(); async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            links.lock().unwrap().of(ProviderId::Claude).check_done(&check, Err(&Failure::unavailable("Нет связи")), Instant::now());
            drop(quiet);
        } });
        let own = AtomicU64::new(0);
        let (hold, phase) = turn_for_answer(&turns, &links, ProviderId::Claude, || Phase::Unavailable, || async { own.fetch_add(1, Ordering::AcqRel); }, || false).await.unwrap();
        assert_eq!((phase, own.load(Ordering::Acquire)), (Phase::Unavailable, 0), "неудача дошла до ответа без второй проверки");
        drop(hold); drop(turns); drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[tokio::test]
    async fn an_answer_checks_a_silent_service_itself_and_can_be_stopped() {
        let (folder, session, turns) = long_room();
        let links = Mutex::new(Links::default());
        let works = AtomicBool::new(false);
        let phase = || if works.load(Ordering::Acquire) { Phase::Working } else { Phase::Unavailable };
        let (hold, after) = turn_for_answer(&turns, &links, ProviderId::Claude, phase, || async { works.store(true, Ordering::Release); }, || false).await.unwrap();
        assert_eq!(after, Phase::Working);
        // The service is taken: the next answer waits, and its button stops the wait.
        let stopped = turn_for_answer(&turns, &links, ProviderId::Claude, phase, || async {}, || true).await;
        assert_eq!(stopped.err().map(|failure| failure.kind), Some(FailureKind::Cancelled));
        drop(hold);
        // The button starts the pauses anew: after a long silence the next try comes in five seconds again.
        let now = Instant::now();
        let fails = || async {
            let mut links = links.lock().unwrap();
            let link = links.of(ProviderId::Claude);
            let check = link.check_started(false);
            link.check_done(&check, Err(&Failure::unavailable("Нет связи")), now);
        };
        for _ in 0..3 { fails().await; }
        assert_eq!(links.lock().unwrap().of(ProviderId::Claude).due(), Some(now + connection::PAUSES[2]));
        drop(turn_for_answer(&turns, &links, ProviderId::Claude, || Phase::Unavailable, fails, || false).await.unwrap());
        assert_eq!(links.lock().unwrap().of(ProviderId::Claude).due(), Some(now + connection::PAUSES[0]));
        drop(turns); drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[tokio::test]
    async fn a_stopped_answer_cancels_its_own_check_and_waits_for_its_end() {
        let (folder, session, turns) = long_room();
        let links = Mutex::new(Links::default());
        let (stop, ended) = (AtomicBool::new(false), AtomicBool::new(false));
        let check = || async {
            let check = links.lock().unwrap().of(ProviderId::Claude).check_started(false);
            stop.store(true, Ordering::Release);
            while !check.cancel.load(Ordering::Acquire) { tokio::time::sleep(Duration::from_millis(5)).await; }
            // The program of the service takes a moment to stop.
            tokio::time::sleep(Duration::from_millis(50)).await;
            ended.store(true, Ordering::Release);
        };
        let turn = turn_for_answer(&turns, &links, ProviderId::Claude, || Phase::Unavailable, check, || stop.load(Ordering::Acquire));
        let stopped = tokio::time::timeout(Duration::from_secs(2), turn).await.expect("«Остановить» прерывает проверку");
        assert_eq!(stopped.err().map(|failure| failure.kind), Some(FailureKind::Cancelled));
        assert!(ended.load(Ordering::Acquire), "сервис отдан только после конца проверки");
        assert!(turns.try_check(ProviderId::Claude).is_some());
        drop(turns); drop(session);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_choice_never_comes_from_the_settings_form() {
        let mut current = Settings::defaults(Path::new("C:/test"));
        current.provider = "claude".into();
        current.only_transcription = true;
        current.chatgpt_model = Some("gpt-answers".into());
        current.antigravity_model = Some("agy-answers".into());
        current.claude_model = Some("claude-answers".into());
        current.chatgpt_translation_model = Some("gpt-translation".into());
        current.claude_translation_model = Some("claude-translation".into());
        current.translation_provider = Some("antigravity".into());
        let mut form = Settings::defaults(Path::new("C:/test"));
        form.chatgpt_model = Some("stale".into());
        form.antigravity_model = Some("stale".into());
        form.antigravity_translation_model = Some("stale".into());
        form.claude_translation_model = Some("stale".into());
        form.whisper_hint = "Омск".into();
        keep_choice(&mut form, &current);
        assert_eq!((form.provider.as_str(), form.only_transcription, form.translation_provider.as_deref()), ("claude", true, Some("antigravity")));
        assert_eq!([form.chatgpt_model.as_deref(), form.antigravity_model.as_deref(), form.claude_model.as_deref()],
            [Some("gpt-answers"), Some("agy-answers"), Some("claude-answers")]);
        assert_eq!([form.chatgpt_translation_model.as_deref(), form.antigravity_translation_model.as_deref(), form.claude_translation_model.as_deref()],
            [Some("gpt-translation"), None, Some("claude-translation")]);
        assert_eq!(form.whisper_hint, "Омск");
    }

    #[test]
    fn an_older_settings_form_moves_no_window_and_switches_no_key() {
        let mut current = Settings::defaults(Path::new("C:/test"));
        let place = answer_window::Place { x: 40, y: 700, width: 900, height: 180 };
        (current.hide_from_capture, current.window_opacity) = (!current.hide_from_capture, 70);
        (current.lone_keys, current.answer_out, current.answer_place) = (false, true, Some(place));
        let mut form = Settings::defaults(Path::new("C:/test"));
        form.whisper_hint = "Омск".into();
        keep_windows(&mut form, &current);
        assert_eq!((form.hide_from_capture, form.window_opacity), (current.hide_from_capture, 70));
        assert_eq!((form.lone_keys, form.answer_out, form.answer_place), (false, true, Some(place)));
        assert_eq!(form.whisper_hint, "Омск");
    }

    #[test]
    fn other_programs_are_heard_only_during_a_talk_with_the_keys_on_and_a_model_to_ask() {
        let mut view = AppState::new(Settings::defaults(Path::new("C:/test")));
        for (listening, lone_keys, only_transcription, heard) in [(true, true, false, true), (false, true, false, false),
            (true, false, false, false), (false, false, false, false), (true, true, true, false)] {
            (view.listening, view.settings.lone_keys, view.settings.only_transcription) = (listening, lone_keys, only_transcription);
            assert_eq!(hears_other_programs(&view), heard, "{listening} {lone_keys} {only_transcription}");
        }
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
        for picture in ["one", "two", "three", "four"] { session.add_screenshot(picture.as_bytes(), Instant::now()).unwrap(); }
        let room = session.room.clone().unwrap();
        let encoded = |picture: &str| base64::engine::general_purpose::STANDARD.encode(picture);
        let shots = |provider, pictures| screenshots_for(&session.store, &room, provider, pictures);
        let Screenshots { images, note, seen, left_out } = shots(ProviderId::Claude, None);
        assert_eq!(images, ["two", "three", "four"].map(encoded));
        assert!(note.contains("реплики #2, #3, #4 в истории") && note.contains("Остальные снимки (1) не приложены."), "{note}");
        assert!(seen && left_out.is_none());
        // A service without pictures leaves them for the next answer from one that sees them. A model behind a key says so under its answer.
        for (provider, pictures, line) in [(ProviderId::Antigravity, None, None), (ProviderId::Api(1), Some(false), Some(NO_PICTURES))] {
            let Screenshots { images, note, seen, left_out } = shots(provider, pictures);
            assert!(images.is_empty() && note.contains("не принимает изображения") && !seen, "{note}");
            assert_eq!(left_out, line);
        }
        assert_eq!(shots(ProviderId::Api(1), None).images.len(), 3, "nobody has told that it takes none");
        // A lost picture stays behind, and the others still go.
        fs::remove_file(directory.join("screenshots").join(&room.id).join(room.entries[3].image.as_deref().unwrap())).unwrap();
        let Screenshots { images, note, .. } = shots(ProviderId::Chatgpt, None);
        assert_eq!(images, ["two", "four"].map(encoded));
        assert!(note.contains("реплики #2, #4 в истории") && note.contains("Остальные снимки (2) не приложены."), "{note}");
        // Where there is nothing to see, nothing is said.
        let empty = session.store.create().unwrap();
        let Screenshots { note, left_out, .. } = screenshots_for(&session.store, &empty, ProviderId::Api(1), Some(false));
        assert_eq!((note.as_str(), left_out), ("", None));
        drop(session); fs::remove_dir_all(directory).unwrap();
    }
}
