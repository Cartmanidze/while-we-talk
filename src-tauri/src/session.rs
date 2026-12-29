use crate::{core::{recognition_hint, AnswerState, Conversation, RoomPrep, SpeechLanguage}, rooms::{Room, RoomRecoveryResult, RoomStore}};
use crate::{providers::{Failure, ProviderId}, translation::{Batch, Outcome, TranslationView, Translator}};
use crate::{chats::{LinkedChat, Program}, compaction::{Compactor, Job}, context::MemoryCheckpoint};
use std::{sync::Arc, time::Instant};

/// A room command arrived for a room that is no longer open.
const ROOM_CHANGED: &str = "Комната уже сменилась. Повтори действие в открытой комнате.";
/// How many chats a room may be linked to.
const MAX_LINKED_CHATS: usize = 5;

pub struct RoomSession {
    pub store: Arc<RoomStore>,
    pub room: Option<Room>,
    pub conversation: Conversation,
    /// The phrases of the open room waiting for a translation. It lives next to the history,
    /// under the same lock, so a result never lands in another room.
    pub translator: Translator,
    /// Background compression of the open room, under the same lock for the same reason.
    pub compactor: Compactor,
    /// A phrase of speech that the window is being shown and the disk does not hold yet. Translation hears of
    /// it right after the write: until then the phrase is on its way to the queue, not missed.
    showing: Option<String>,
}

impl RoomSession {
    pub fn trash(&mut self,id:&str)->Result<(),String> {
        if !crate::rooms::valid_id(id) { return Err("Некорректный идентификатор комнаты".into()); }
        let snapshot=self.room.as_ref().map(|room| {
            let mut snapshot=room.clone();snapshot.entries=self.conversation.entries();snapshot.refresh_title();snapshot
        });
        if let Some(snapshot)=&snapshot { self.store.save(snapshot)?; }
        self.store.trash_room(id)?;
        if self.room.as_ref().is_some_and(|room|room.id==id) {
            self.room=None;self.conversation=Conversation::default();self.translator.reset();self.compactor.reset();
        } else { self.room=snapshot; }
        Ok(())
    }
    pub fn restore(&mut self,id:&str)->Result<(),String> { self.store.restore_room(id) }
    pub fn new(store: RoomStore) -> Self {
        Self { store: Arc::new(store), room: None, conversation: Conversation::default(), translator: Translator::default(),
            compactor: Compactor::default(), showing: None }
    }
    fn activate(&mut self, room: Room) {
        self.conversation = Conversation::from_entries(room.entries.clone());
        self.room = Some(room);
        // Phrases that waited in the room before are missed: only «Перевести» sends them.
        self.translator.reset();
        // A compression of the room left behind saves nothing here.
        self.compactor.reset();
    }
    pub fn create(&mut self) -> Result<(), String> {
        self.save()?;
        let room = self.store.create()?;
        self.activate(room);
        Ok(())
    }
    pub fn open(&mut self, id: &str) -> Result<(), String> {
        self.save()?;
        let room = self.store.load(id)?;
        self.activate(room);
        Ok(())
    }
    /// A new room with the preparation, linked chats and speech language of the open room `room_id`, and nothing else from it.
    pub fn create_like(&mut self, room_id: &str) -> Result<(), String> {
        let room = self.open_room(room_id)?;
        let (prep, language, linked_chats) = (room.prep.clone(), room.language, room.linked_chats.clone());
        self.save()?;
        let room = self.store.create_with(prep, language, linked_chats)?;
        self.activate(room);
        Ok(())
    }
    pub fn recover(&mut self, id:&str)->Result<RoomRecoveryResult,String> {
        let info=self.store.recovery_info(id)?;
        if info.primary_error.is_none() { return Err("Основной файл комнаты исправен; восстановление не требуется".into()); }
        if !info.available {
            return Err(format!("Нет исправной резервной копии для восстановления. {}",info.backup_error.or(info.primary_error).unwrap_or_default()));
        }
        let preserved_memory_path=if let Some(room)=self.room.as_ref().filter(|room|room.id==id) {
            let mut snapshot=room.clone();snapshot.entries=self.conversation.entries();snapshot.refresh_title();
            Some(self.store.preserve_unsaved(&snapshot)?)
        } else { self.save()?;None };
        let mut recovered=self.store.recover(id).map_err(|error|match &preserved_memory_path {
            Some(path)=>format!("{error}. Несохранённая история сохранена: {path}"),None=>error,
        })?;
        recovered.preserved_memory_path=preserved_memory_path;
        self.activate(recovered.room.clone());
        Ok(recovered)
    }
    pub fn save(&mut self) -> Result<(), String> {
        self.refresh();
        self.write()
    }
    /// Brings the room in memory up to date with the conversation. Nothing is written.
    fn refresh(&mut self) {
        if let Some(room) = self.room.as_mut() {
            room.entries = self.conversation.entries();
            room.refresh_title();
            room.updated_at = chrono::Utc::now().to_rfc3339();
        }
    }
    /// Writes the open room as it is in memory.
    fn write(&self) -> Result<(), String> {
        // Keep unsaved text in memory on disk errors; switching rooms retries this write first.
        self.room.as_ref().map_or(Ok(()), |room| self.store.save(room))
    }
    pub fn add_utterance(&mut self, source: &str, text: &str, when: Instant) -> Result<bool, String> {
        if self.room.is_none() { return Err("Сначала создай или открой комнату".into()); }
        let added = self.conversation.add_utterance(source, text, when);
        if added { self.save()?; }
        Ok(added)
    }
    /// A phrase of speech that `began` then, decoded in `language`. In a room that translates it waits for a translation.
    /// `shown` runs once the phrase is in the room in memory and before the room is written: the window is told
    /// there. Translation learns about the phrase after the write, also when the write fails (the error is returned).
    /// Returns whether the phrase was new: empty or invalid speech is ignored and `shown` does not run for it.
    pub fn add_speech_shown(&mut self, source: &str, text: &str, language: &str, began: Instant,
        shown: impl FnOnce(&RoomSession)) -> Result<bool, String> {
        let room = self.room.as_ref().ok_or("Сначала создай или открой комнату")?;
        // The memory and the mark of the shown screenshots count the first entries, so none may come among those.
        let settled = room.memory_through.max(room.screenshots_through).max(self.compactor.retelling());
        let Some(id) = self.conversation.add_speech(source, text, language, room.translate, began, settled) else { return Ok(false); };
        self.refresh();
        self.showing = Some(id.clone());
        shown(self);
        self.showing = None;
        // The room goes to disk exactly as it was shown.
        let written = self.write();
        // The phrase is on screen and in memory even when the write failed: translation learns of it either way.
        if self.conversation.awaits_translation(&id) { self.translator.phrase_added(&id); }
        written?;
        Ok(true)
    }
    /// A phrase of speech that nobody waits to see: straight into the room and to disk.
    #[cfg(test)]
    pub fn add_speech(&mut self, source: &str, text: &str, language: &str, began: Instant) -> Result<bool, String> {
        self.add_speech_shown(source, text, language, began, |_| {})
    }
    /// The speech language of the open room `room_id`. Phrases decoded after this use it.
    pub fn set_language(&mut self, room_id: &str, language: SpeechLanguage) -> Result<(), String> {
        self.open_room(room_id)?.language = language;
        self.save()
    }
    /// What the recogniser gets with every phrase: the terms to expect (those of the open room, then
    /// `global_hint` from the settings) and the speech language of the room.
    pub fn recognition(&self, global_hint: &str) -> (String, SpeechLanguage) {
        let (terms, language) = self.room.as_ref().map_or(("", SpeechLanguage::default()), |room| (room.prep.terms.as_str(), room.language));
        (recognition_hint(terms, global_hint), language)
    }
    /// The preparation of the open room `room_id`. The next answer or summary reads it.
    pub fn set_prep(&mut self, room_id: &str, prep: RoomPrep) -> Result<(), String> {
        let room = self.open_room(room_id)?;
        prep.validate()?;
        room.prep = prep;
        self.save()
    }
    /// Links a chat to the open room `room_id`. A chat that is there already only gets its name of today.
    pub fn link_chat(&mut self, room_id: &str, chat: LinkedChat) -> Result<(), String> {
        let chats = &mut self.open_room(room_id)?.linked_chats;
        match chats.iter().position(|linked| (linked.program, &linked.id) == (chat.program, &chat.id)) {
            Some(linked) => chats[linked] = chat,
            None if chats.len() < MAX_LINKED_CHATS => chats.push(chat),
            None => return Err(format!("К комнате можно привязать до {MAX_LINKED_CHATS} чатов. Отвяжи лишний и попробуй ещё раз.")),
        }
        self.save()
    }
    pub fn unlink_chat(&mut self, room_id: &str, program: Program, id: &str) -> Result<(), String> {
        self.open_room(room_id)?.linked_chats.retain(|linked| (linked.program, linked.id.as_str()) != (program, id));
        self.save()
    }
    /// Whether new phrases of speech in the open room `room_id` wait for a translation.
    pub fn set_translate(&mut self, room_id: &str, translate: bool) -> Result<(), String> {
        self.open_room(room_id)?.translate = translate;
        // Turned off: the running request is cancelled, and its phrases and the queue become missed.
        if !translate { self.translator.reset(); }
        self.save()
    }
    /// The next translation request for `provider` in the open room, if one may start now.
    pub fn next_translation(&mut self, provider: ProviderId) -> Option<Batch> {
        let room = self.room.as_ref().filter(|room| room.translate)?;
        let room_id = room.id.clone();
        self.translator.next_batch(&room_id, provider, &self.conversation.entries())
    }
    /// Writes the translations of a finished batch into its room and saves it, if that room is still open.
    pub fn finish_translation(&mut self, batch: &Batch, outcome: Outcome) -> Result<(), String> {
        let finished = self.translator.finish(batch, outcome);
        if !self.room.as_ref().is_some_and(|room| room.id == batch.room_id) { return Ok(()); }
        let mut changed = false;
        for (id, text) in &finished.translated { changed |= self.conversation.set_translation(id, text); }
        for id in &finished.given_up { changed |= self.conversation.stop_awaiting_translation(id); }
        if changed { self.save()?; }
        Ok(())
    }
    pub fn translation_view(&self) -> TranslationView {
        let Some(room) = &self.room else { return TranslationView::default(); };
        let mut entries = self.conversation.entries();
        // The phrase being shown joins the queue right after the write: it is not one that translation missed.
        if let Some(entry) = self.showing.as_ref().and_then(|id| entries.iter_mut().rev().find(|entry| &entry.id == id)) {
            entry.awaiting_translation = false;
        }
        let mut view = self.translator.view(&entries);
        // A room without translation waits for nothing.
        if !room.translate { view.waiting = None; }
        view
    }
    /// The next background compression for `provider` in the open room, if one may start now.
    /// `alone`: the service takes one request at a time, and its translation goes first.
    pub fn next_compaction(&mut self, provider: ProviderId, alone: bool, budget: usize) -> Option<Job> {
        let room = self.room.as_ref()?;
        if alone && self.translator.goes_first() { return None; }
        let memory = MemoryCheckpoint { memory: room.memory.clone(), through: room.memory_through };
        self.compactor.next_job(&room.id, provider, alone, &self.conversation.entries(), memory, &room.prep, budget)
    }
    /// Whether the next part of `job` may go. Background compression spends the limit only while listening runs, and in
    /// a service that takes one request at a time the translation goes first.
    pub fn compaction_may_go_on(&self, job: &Job) -> bool {
        self.compactor.listening() && !(job.alone && self.translator.goes_first())
    }
    /// Saves a part of `job` as the memory of the open room, if the job still belongs to it and to its memory.
    pub fn save_compaction(&mut self, job: &Job, checkpoint: MemoryCheckpoint) -> Result<(), Failure> {
        let (room_id, memory_now) = match self.room.as_ref() {
            Some(room) => (room.id.clone(), MemoryCheckpoint { memory: room.memory.clone(), through: room.memory_through }),
            None => (String::new(), MemoryCheckpoint { memory: String::new(), through: 0 }),
        };
        if !self.compactor.may_save(job, &room_id, &memory_now, &checkpoint) { return Err(Failure::cancelled()); }
        self.set_memory(checkpoint.memory, checkpoint.through).map_err(Failure::refused)
    }
    pub fn finish_compaction(&mut self, job: &Job, result: Result<(), Failure>) { self.compactor.finish(job, result, Instant::now()); }
    /// What the footer says about background compression in the open room.
    pub fn compaction_view(&self) -> Option<String> {
        self.room.as_ref()?;
        self.compactor.view()
    }
    /// «Продолжить» in the open room `room_id`: new phrases are translated again.
    pub fn resume_translation(&mut self, room_id: &str) -> Result<(), String> {
        self.open_room(room_id)?;
        self.translator.resume();
        Ok(())
    }
    /// «Перевести» in the open room `room_id`: the missed phrases go, after the live ones.
    pub fn translate_missed(&mut self, room_id: &str) -> Result<(), String> {
        if !self.open_room(room_id)?.translate { return Err("Включи перевод в шапке комнаты".into()); }
        self.translator.request_missed();
        Ok(())
    }
    fn open_room(&mut self, room_id: &str) -> Result<&mut Room, String> {
        self.room.as_mut().filter(|room| room.id == room_id).ok_or_else(|| ROOM_CHANGED.to_string())
    }
    /// Saves the picture `taken` then next to the room and adds the screenshot to its history.
    pub fn add_screenshot(&mut self, png: &[u8], taken: Instant) -> Result<(), String> {
        let id = self.room.as_ref().ok_or("Сначала создай или открой комнату")?.id.clone();
        let name = self.store.save_screenshot(&id, png)?;
        self.conversation.add_screenshot(&name, taken);
        self.save()
    }
    /// A model has seen the screenshots up to the entry `last`. The next save keeps this.
    /// By its id and not by its place: a phrase that came since then may stand above it.
    pub fn screenshots_shown(&mut self, last: &str) {
        let Some(room) = self.room.as_mut() else { return; };
        let through = room.entries.iter().rposition(|entry| entry.id == last).map_or(0, |place| place + 1);
        room.screenshots_through = room.screenshots_through.max(through);
    }
    pub fn add_answer(&mut self, answer: AnswerState) -> Result<(), String> {
        let room = self.room.as_mut().ok_or("Комната не открыта")?;
        self.conversation.add_answer(&answer.text);
        room.answer = answer;
        self.save()
    }
    pub fn set_memory(&mut self, text: String, through: usize) -> Result<(), String> {
        let room = self.room.as_mut().ok_or("Комната не открыта")?;
        if through > self.conversation.entries().len() || (through > 0 && text.trim().is_empty()) {
            return Err("Изменились границы контекста комнаты".into());
        }
        room.memory = text; room.memory_through = through;
        self.save()?;
        self.compactor.start_anew();
        Ok(())
    }
    /// Saves what the button has retold of `copy`, the open room as it was when the request began. A phrase that came since
    /// then may stand among the retold ones: such a memory is without it, so it serves that request alone.
    pub fn save_button_compaction(&mut self, copy: &Room, checkpoint: MemoryCheckpoint) -> Result<(), String> {
        if !self.room.as_ref().is_some_and(|open| open.begins_like(copy, checkpoint.through)) { return Ok(()); }
        self.set_memory(checkpoint.memory, checkpoint.through)
    }
    pub fn set_summary(&mut self, text: String, through: usize) -> Result<(), String> {
        let room = self.room.as_mut().ok_or("Комната не открыта")?;
        if through > self.conversation.entries().len() { return Err("Изменились границы итога комнаты".into()); }
        room.summary = text; room.summary_through = through;
        self.save()?;
        // The service works, so the button may try to compress again too.
        self.compactor.start_anew();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    fn cleanup(path: std::path::PathBuf) {
        for entry in std::fs::read_dir(&path).unwrap() {
            let entry=entry.unwrap();
            // The trash and the screenshots are folders; everything else is a file.
            if entry.file_type().unwrap().is_dir() { std::fs::remove_dir_all(entry.path()).unwrap(); }
            else { std::fs::remove_file(entry.path()).unwrap(); }
        }
        std::fs::remove_dir(path).unwrap();
    }
    /// A room past the threshold of background compression under a 52 KB budget.
    fn long_room(path: &std::path::Path) -> RoomSession {
        let mut session = RoomSession::new(RoomStore::open(path.to_path_buf()).unwrap());
        session.create().unwrap();
        for index in 0..200 { session.add_utterance("user", &format!("{index}: {}", "слово ".repeat(25)), Instant::now()).unwrap(); }
        session.compactor.set_listening(true);
        session
    }
    #[test]
    fn a_compression_saves_only_into_its_own_room() {
        use std::sync::atomic::Ordering;
        let path = std::env::temp_dir().join(format!("sobesednik-compaction-{:032x}", rand::random::<u128>()));
        let mut session = long_room(&path);
        let first = session.room.as_ref().unwrap().id.clone();
        let job = session.next_compaction(ProviderId::Claude, false, 52_428).expect("история перешла порог");
        session.save_compaction(&job, MemoryCheckpoint { memory: "Пересказ".into(), through: 50 }).unwrap();
        assert_eq!(session.room.as_ref().map(|room| (room.memory.as_str(), room.memory_through)), Some(("Пересказ", 50)));
        // Listening stops and another room opens while the compression still runs.
        session.compactor.set_listening(false);
        session.create().unwrap();
        assert!(job.cancel.load(Ordering::Acquire));
        assert_eq!(session.save_compaction(&job, MemoryCheckpoint { memory: "Пересказ 2".into(), through: 90 }).unwrap_err(), Failure::cancelled());
        assert!(session.room.as_ref().unwrap().memory.is_empty());
        assert_eq!(session.compaction_view(), None);
        session.open(&first).unwrap();
        assert_eq!(session.room.as_ref().unwrap().memory, "Пересказ");
        drop(session);
        cleanup(path);
    }
    fn place(session: &RoomSession, text: &str) -> usize {
        session.room.as_ref().unwrap().entries.iter().position(|entry| entry.text == text).unwrap()
    }
    #[test]
    fn a_late_phrase_stays_below_what_is_retold_and_what_is_being_retold() {
        let path = std::env::temp_dir().join(format!("sobesednik-compaction-{:032x}", rand::random::<u128>()));
        // It began before everything in the room, so only the compression keeps it from the top.
        let began = Instant::now();
        let mut session = long_room(&path);
        let job = session.next_compaction(ProviderId::Claude, false, 52_428).expect("история перешла порог");
        session.add_speech("system", "Пока идёт сжатие", "ru", began).unwrap();
        assert_eq!(place(&session, "Пока идёт сжатие"), job.target);
        session.save_compaction(&job, MemoryCheckpoint { memory: "Пересказ".into(), through: job.target }).unwrap();
        session.finish_compaction(&job, Ok(()));
        // The one that began earlier still may go above the first phrase, but not among the retold.
        session.add_speech("system", "После сжатия", "ru", began - Duration::from_secs(1)).unwrap();
        assert_eq!((place(&session, "После сжатия"), place(&session, "Пока идёт сжатие")), (job.target, job.target + 1));
        drop(session);
        cleanup(path);
    }
    #[test]
    fn the_button_saves_no_memory_in_which_a_phrase_that_came_meanwhile_would_count_as_retold() {
        let path = std::env::temp_dir().join(format!("sobesednik-compaction-{:032x}", rand::random::<u128>()));
        let began = Instant::now();
        let mut session = RoomSession::new(RoomStore::open(path.clone()).unwrap());
        session.create().unwrap();
        for index in 0..4 { session.add_utterance("user", &format!("Реплика {index}"), began + Duration::from_secs(1)).unwrap(); }
        // The room as it was when the request began.
        let copy = session.room.clone().unwrap();
        let retold = |text: &str, through| MemoryCheckpoint { memory: text.into(), through };
        let memory = |session: &RoomSession| { let room = session.room.as_ref().unwrap(); (room.memory.clone(), room.memory_through) };
        session.add_speech("microphone", "Новая фраза", "ru", began + Duration::from_secs(2)).unwrap();
        session.save_button_compaction(&copy, retold("Одна реплика", 1)).unwrap();
        assert_eq!(memory(&session), ("Одна реплика".into(), 1));
        // It goes right below the retold one, above the others that the request has.
        session.add_speech("system", "Ранняя фраза", "ru", began).unwrap();
        assert_eq!(place(&session, "Ранняя фраза"), 1);
        session.save_button_compaction(&copy, retold("Три реплики", 3)).unwrap();
        assert_eq!(memory(&session), ("Одна реплика".into(), 1));
        drop(session);
        cleanup(path);
    }
    #[test]
    fn a_compression_of_another_room_does_not_hold_the_phrases_of_this_one() {
        let path = std::env::temp_dir().join(format!("sobesednik-compaction-{:032x}", rand::random::<u128>()));
        let mut session = long_room(&path);
        let job = session.next_compaction(ProviderId::Claude, false, 52_428).expect("история перешла порог");
        session.create().unwrap();
        let began = Instant::now();
        session.add_speech("microphone", "Угу", "ru", began + Duration::from_secs(5)).unwrap();
        session.add_speech("system", "Длинный вопрос", "ru", began).unwrap();
        assert_eq!((place(&session, "Длинный вопрос"), place(&session, "Угу")), (0, 1));
        session.finish_compaction(&job, Ok(()));
        drop(session);
        cleanup(path);
    }
    #[test]
    fn a_memory_that_the_button_saved_lets_the_background_compression_go_again() {
        let path = std::env::temp_dir().join(format!("sobesednik-compaction-{:032x}", rand::random::<u128>()));
        let mut session = long_room(&path);
        let job = session.next_compaction(ProviderId::Claude, false, 52_428).unwrap();
        session.finish_compaction(&job, Err(Failure::refused("Достигнут лимит подписки")));
        assert!(session.compaction_view().is_some() && session.next_compaction(ProviderId::Claude, false, 52_428).is_none());
        session.set_memory("Пересказ".into(), 20).unwrap();
        assert_eq!(session.compaction_view(), None);
        assert!(session.next_compaction(ProviderId::Claude, false, 52_428).is_some());
        drop(session);
        cleanup(path);
    }
    #[test]
    fn a_compression_waits_for_translation_where_one_request_goes_at_a_time() {
        let path = std::env::temp_dir().join(format!("sobesednik-compaction-{:032x}", rand::random::<u128>()));
        let mut session = long_room(&path);
        let room_id = session.room.as_ref().unwrap().id.clone();
        session.set_translate(&room_id, true).unwrap();
        session.add_speech("system", "Tell me about Omsk", "en", Instant::now()).unwrap();
        assert!(session.next_compaction(ProviderId::Antigravity, true, 52_428).is_none(), "где запрос один, перевод идёт первым");
        let mut job = session.next_compaction(ProviderId::Claude, false, 52_428).expect("у Claude сжатие идёт рядом с переводом");
        assert!(session.compaction_may_go_on(&job));
        job.alone = true;
        assert!(!session.compaction_may_go_on(&job), "и между частями тоже");
        drop(session);
        cleanup(path);
    }
    fn last(session: &RoomSession) -> String { session.room.as_ref().unwrap().entries.last().unwrap().id.clone() }
    fn unseen(session: &RoomSession) -> Vec<Vec<u8>> {
        let room = session.room.as_ref().unwrap();
        room.unseen_screenshots().into_iter().map(|(_, name)| session.store.read_screenshot(&room.id, name).unwrap()).collect()
    }
    #[test]
    fn speech_waits_for_translation_only_while_the_room_translates() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());
        assert!(session.add_speech("system","Hello","en",Instant::now()).is_err());
        session.create().unwrap();let id=session.room.as_ref().unwrap().id.clone();
        assert!(session.add_speech("system","Hello","en",Instant::now()).unwrap());
        session.set_translate(&id,true).unwrap();
        assert!(session.add_speech("system","How are you?","en",Instant::now()).unwrap());
        session.add_utterance("user","Заметка",Instant::now()).unwrap();
        session.set_translate(&id,false).unwrap();
        assert!(session.add_speech("system","Bye","en",Instant::now()).unwrap());
        let waiting:Vec<bool>=session.conversation.entries().iter().map(|entry|entry.awaiting_translation).collect();
        assert_eq!(waiting,[false,true,false,false]);
        // The mark is in the file, not only in memory.
        let saved=session.store.load(&id).unwrap();
        assert_eq!(saved.entries.iter().map(|entry|entry.awaiting_translation).collect::<Vec<_>>(),waiting);
        drop(session);cleanup(path);
    }
    fn translating_room(path:&std::path::Path)->(RoomSession,String) {
        let mut session=RoomSession::new(RoomStore::open(path.to_path_buf()).unwrap());session.create().unwrap();
        let id=session.room.as_ref().unwrap().id.clone();
        session.set_translate(&id,true).unwrap();
        (session,id)
    }
    fn reply(pairs:&[(&str,&str)])->Outcome {
        Outcome::Reply(serde_json::Value::Object(pairs.iter().map(|(id,text)|(id.to_string(),(*text).into())).collect()).to_string())
    }
    #[test]
    fn the_window_learns_about_a_phrase_before_the_disk_and_translation_after_it() {
        let path = std::env::temp_dir().join(format!("sobesednik-session-{:032x}", rand::random::<u128>()));
        let (mut session, id) = translating_room(&path);
        let mut seen = None;
        let added = session.add_speech_shown("system", "Hello", "en", Instant::now(), |session| {
            let in_memory: Vec<String> = session.room.as_ref().unwrap().entries.iter().map(|entry| entry.text.clone()).collect();
            seen = Some((in_memory, session.store.load(&id).unwrap().entries.len(), session.translation_view(), session.translator.waiting()));
        }).unwrap();
        assert!(added);
        // Shown: in the room in memory, not in the file, not counted as missed, and translation has not heard of it.
        assert_eq!(seen, Some((vec!["Hello".to_string()], 0, TranslationView::default(), false)));
        assert_eq!(session.store.load(&id).unwrap().entries.len(), 1);
        assert!(session.translator.waiting());
        assert_eq!(session.translation_view(), TranslationView::default());
        drop(session); cleanup(path);
    }
    #[test]
    fn a_phrase_that_could_not_be_written_stays_shown_and_translation_learns_of_it() {
        let path = std::env::temp_dir().join(format!("sobesednik-session-{:032x}", rand::random::<u128>()));
        let (mut session, id) = translating_room(&path);
        let file = path.join(format!("{id}.json"));
        let original = std::fs::read(&file).unwrap();
        std::fs::write(&file, b"broken test file").unwrap();
        let mut shown = false;
        assert!(session.add_speech_shown("system", "Hello", "en", Instant::now(), |_| shown = true).is_err());
        assert!(shown);
        assert_eq!(session.room.as_ref().unwrap().entries.len(), 1);
        // The phrase is on screen and in memory, so translation is told of it as of any other: it is not missed.
        assert!(session.translator.waiting());
        assert_eq!(session.translation_view().missed, 0);
        std::fs::write(&file, original).unwrap();
        session.save().unwrap();
        assert_eq!(session.store.load(&id).unwrap().entries[0].text, "Hello");
        drop(session); cleanup(path);
    }
    #[test]
    fn a_matching_spoken_reply_is_shown_and_saved_on_its_own_channel() {
        let path = std::env::temp_dir().join(format!("sobesednik-session-{:032x}", rand::random::<u128>()));
        let mut session = RoomSession::new(RoomStore::open(path.clone()).unwrap());
        let (now, mut shown) = (Instant::now(), 0);
        assert!(session.add_speech_shown("system", "Привет, как дела", "ru", now, |_| shown += 1).is_err(), "no room is open");
        session.create().unwrap();
        assert!(session.add_speech_shown("system", "Привет, как дела", "ru", now, |_| shown += 1).unwrap());
        assert!(session.add_speech_shown("microphone", "Привет, как дела", "ru", now + Duration::from_secs(1), |_| shown += 1).unwrap());
        assert_eq!((shown, session.conversation.entries().len()), (2, 2));
        assert_eq!(session.store.load(&session.room.as_ref().unwrap().id).unwrap().entries.len(), 2);
        drop(session); cleanup(path);
    }
    #[test]
    fn a_translation_is_saved_with_its_phrase_and_survives_a_restart() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let (mut session,id)=translating_room(&path);
        assert!(session.add_speech("system","Hello","en",Instant::now()).unwrap());
        let batch=session.next_translation(ProviderId::Claude).unwrap();
        assert_eq!((batch.room_id.as_str(),batch.ids.len()),(id.as_str(),1));
        assert!(session.translation_view().working);
        let phrase=batch.ids[0].clone();
        session.finish_translation(&batch,reply(&[(&phrase,"Привет")])).unwrap();
        assert_eq!(session.translation_view(),TranslationView::default());
        drop(session);
        let room=RoomStore::open(path.clone()).unwrap().load(&id).unwrap();
        assert_eq!((room.entries[0].translation.as_deref(),room.entries[0].awaiting_translation),(Some("Привет"),false));
        cleanup(path);
    }
    #[test]
    fn reopening_a_room_leaves_missed_phrases_for_the_button() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let (mut session,id)=translating_room(&path);
        session.add_speech("system","Hello","en",Instant::now()).unwrap();
        session.add_speech("system","Bye","en",Instant::now()).unwrap();
        session.create().unwrap();
        session.open(&id).unwrap();
        assert!(session.next_translation(ProviderId::Claude).is_none());
        assert_eq!(session.translation_view().missed,2);
        assert!(session.translate_missed("0123456789abcdef0123456789abcdef").unwrap_err().contains("Комната уже сменилась"));
        session.translate_missed(&id).unwrap();
        assert!(session.translation_view().missed_running);
        assert_eq!(session.next_translation(ProviderId::Claude).unwrap().ids.len(),2);
        drop(session);cleanup(path);
    }
    #[test]
    fn a_translation_for_a_room_that_was_closed_is_not_saved_anywhere() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let (mut session,first)=translating_room(&path);
        session.add_speech("system","Hello","en",Instant::now()).unwrap();
        let batch=session.next_translation(ProviderId::Claude).unwrap();
        // The next room numbers its phrases from the start too: the same id must not take the old translation.
        session.create().unwrap();let second=session.room.as_ref().unwrap().id.clone();
        session.set_translate(&second,true).unwrap();
        session.add_speech("system","Hello","en",Instant::now()).unwrap();
        assert!(batch.cancel.load(std::sync::atomic::Ordering::Acquire));
        let phrase=batch.ids[0].clone();
        session.finish_translation(&batch,reply(&[(&phrase,"Привет")])).unwrap();
        assert_eq!(session.conversation.entries()[0].translation,None);
        for id in [&first,&second] {
            let room=session.store.load(id).unwrap();
            assert_eq!((room.entries[0].translation.clone(),room.entries[0].awaiting_translation),(None,true));
        }
        drop(session);cleanup(path);
    }
    #[test]
    fn turning_translation_off_keeps_waiting_phrases_as_missed() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let (mut session,id)=translating_room(&path);
        session.add_speech("system","Hello","en",Instant::now()).unwrap();
        session.add_speech("system","Bye","en",Instant::now()).unwrap();
        let batch=session.next_translation(ProviderId::Claude).unwrap();
        session.set_translate(&id,false).unwrap();
        assert!(batch.cancel.load(std::sync::atomic::Ordering::Acquire));
        session.finish_translation(&batch,Outcome::Failed(Failure::cancelled())).unwrap();
        assert_eq!(session.translation_view(),TranslationView { missed: 2, ..Default::default() });
        assert_eq!(session.translate_missed(&id).unwrap_err(),"Включи перевод в шапке комнаты");
        assert!(session.next_translation(ProviderId::Claude).is_none());
        // New phrases no longer wait for a translation.
        session.add_speech("system","More","en",Instant::now()).unwrap();
        assert!(!session.conversation.entries()[2].awaiting_translation);
        drop(session);cleanup(path);
    }
    #[test]
    fn a_phrase_given_up_by_the_model_stops_waiting_in_the_file() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let (mut session,id)=translating_room(&path);
        session.add_speech("system","Hm","en",Instant::now()).unwrap();
        session.add_speech("system","World","en",Instant::now()).unwrap();
        let world=session.conversation.entries()[1].id.clone();
        // The model translates the other phrase and leaves this one out, then leaves it out again.
        // Only a room that translates says that its translation waits.
        session.translator.service_waits(Some(crate::connection::Wait { text: Some("Перевод ждёт".into()), keep_queue: true }));
        assert_eq!(session.translation_view().waiting.as_deref(), Some("Перевод ждёт"));
        session.room.as_mut().unwrap().translate = false;
        assert_eq!(session.translation_view().waiting, None);
        session.room.as_mut().unwrap().translate = true;
        session.translator.service_waits(None);
        let batch=session.next_translation(ProviderId::Claude).unwrap();
        session.finish_translation(&batch,reply(&[(&world,"Мир")])).unwrap();
        let batch=session.next_translation(ProviderId::Claude).unwrap();
        session.finish_translation(&batch,reply(&[])).unwrap();
        assert!(session.next_translation(ProviderId::Claude).is_none());
        assert_eq!(session.translation_view().missed,0);
        let room=session.store.load(&id).unwrap();
        assert_eq!((room.entries[0].translation.clone(),room.entries[0].awaiting_translation),(None,false));
        drop(session);cleanup(path);
    }
    #[test]
    fn language_and_translation_belong_to_the_open_room_and_survive_a_restart() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());session.create().unwrap();
        let id=session.room.as_ref().unwrap().id.clone();
        session.set_language(&id,SpeechLanguage::En).unwrap();
        session.set_translate(&id,true).unwrap();
        let other="0123456789abcdef0123456789abcdef";
        assert!(session.set_language(other,SpeechLanguage::Ru).unwrap_err().contains("Комната уже сменилась"));
        assert!(session.set_translate(other,false).unwrap_err().contains("Комната уже сменилась"));
        drop(session);
        let room=RoomStore::open(path.clone()).unwrap().load(&id).unwrap();
        assert_eq!((room.language,room.translate),(SpeechLanguage::En,true));
        cleanup(path);
    }
    #[test]
    fn a_screenshot_is_saved_with_its_room_and_survives_a_restart() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());
        assert!(session.add_screenshot(b"\x89PNG without a room",Instant::now()).is_err());
        session.create().unwrap();let id=session.room.as_ref().unwrap().id.clone();
        session.add_utterance("user","Что на экране?",Instant::now()).unwrap();
        session.add_screenshot(b"\x89PNG first",Instant::now()).unwrap();
        let shot=session.conversation.entries()[1].clone();
        assert_eq!(shot.source,"screenshot");
        assert_eq!(session.store.read_screenshot(&id,shot.image.as_deref().unwrap()).unwrap(),b"\x89PNG first");
        drop(session);
        let room=RoomStore::open(path.clone()).unwrap().load(&id).unwrap();
        assert_eq!(room.entries.len(),2);assert_eq!(room.entries[1].image,shot.image);
        cleanup(path);
    }
    #[test]
    fn the_model_is_shown_each_screenshot_once() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());session.create().unwrap();
        let id=session.room.as_ref().unwrap().id.clone();
        session.add_screenshot(b"first",Instant::now()).unwrap();
        assert_eq!(unseen(&session),[b"first".to_vec()]);
        // The answer is asked with what the room holds at that moment.
        // A screenshot taken while the answer is written waits for the next request.
        let asked=last(&session);
        session.add_screenshot(b"second",Instant::now()).unwrap();
        session.screenshots_shown(&asked);
        session.add_answer(AnswerState { text: "Ответ".into(), ..Default::default() }).unwrap();
        assert_eq!(unseen(&session),[b"second".to_vec()]);
        drop(session);
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());session.open(&id).unwrap();
        assert_eq!(unseen(&session),[b"second".to_vec()]);
        drop(session);cleanup(path);
    }
    #[test]
    fn a_phrase_that_goes_above_a_seen_screenshot_does_not_show_it_again() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());session.create().unwrap();
        let began=Instant::now();
        session.add_screenshot(b"first",began+Duration::from_secs(1)).unwrap();
        let asked=last(&session);
        // While the answer is written comes the text of a phrase that was said before the screenshot, and one more screenshot.
        session.add_speech("system","Посмотри на экран","ru",began).unwrap();
        assert_eq!(place(&session,"Посмотри на экран"),0);
        session.add_screenshot(b"second",began+Duration::from_secs(2)).unwrap();
        session.screenshots_shown(&asked);
        assert_eq!(unseen(&session),[b"second".to_vec()]);
        // Without an answer in the history nothing but the mark itself keeps the next phrase below.
        session.add_speech("system","И сюда","ru",began).unwrap();
        assert_eq!(unseen(&session),[b"second".to_vec()]);
        drop(session);cleanup(path);
    }
    #[test]
    fn the_mark_of_shown_screenshots_moves_only_forward_and_stays_in_the_history() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());session.create().unwrap();
        session.add_utterance("user","Что на экране?",Instant::now()).unwrap();
        let before=last(&session);
        session.add_screenshot(b"first",Instant::now()).unwrap();
        session.screenshots_shown(&last(&session));
        // A request that saw less does not bring a picture back, nor does one about an entry that is not here.
        for other in [before.as_str(),"404"] { session.screenshots_shown(other); }
        assert!(unseen(&session).is_empty());
        assert_eq!(session.room.as_ref().unwrap().screenshots_through,2);
        session.add_answer(AnswerState { text: "Ответ".into(), ..Default::default() }).unwrap();
        drop(session);cleanup(path);
    }
    #[test]
    fn trash_clears_active_room_and_restore_does_not_open_it() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());session.create().unwrap();
        let id=session.room.as_ref().unwrap().id.clone();
        session.add_utterance("user","Полная история удаляемой комнаты",Instant::now()).unwrap();
        session.trash(&id).unwrap();assert!(session.room.is_none());assert!(session.conversation.entries().is_empty());
        assert_eq!(session.store.trash_list().unwrap().len(),1);
        session.restore(&id).unwrap();assert!(session.room.is_none());assert!(session.conversation.entries().is_empty());
        session.open(&id).unwrap();assert_eq!(session.conversation.entries()[0].text,"Полная история удаляемой комнаты");
        drop(session);cleanup(path);
    }
    #[test]
    fn failed_active_save_prevents_trash_and_preserves_ram() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());session.create().unwrap();
        let id=session.room.as_ref().unwrap().id.clone();let primary=path.join(format!("{id}.json"));
        std::fs::write(&primary,b"corrupt primary").unwrap();
        assert!(session.add_utterance("user","Новая реплика должна остаться в памяти",Instant::now()).is_err());
        let before=serde_json::to_vec(session.room.as_ref().unwrap()).unwrap();
        assert!(session.trash(&id).is_err());assert_eq!(serde_json::to_vec(session.room.as_ref().unwrap()).unwrap(),before);
        assert_eq!(session.conversation.entries()[0].text,"Новая реплика должна остаться в памяти");
        assert!(session.store.trash_list().unwrap().is_empty());assert_eq!(std::fs::read(primary).unwrap(),b"corrupt primary");
        drop(session);cleanup(path);
    }
    #[test]
    fn trashing_an_inactive_room_keeps_current_conversation_and_failed_marker_does_not_switch_it() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());session.create().unwrap();
        let first=session.room.as_ref().unwrap().id.clone();session.add_utterance("user","Первая комната",Instant::now()).unwrap();
        session.create().unwrap();let second=session.room.as_ref().unwrap().id.clone();session.add_utterance("user","Текущая комната",Instant::now()).unwrap();
        std::fs::write(path.join("trash"),b"not a directory").unwrap();
        let before=serde_json::to_vec(session.room.as_ref().unwrap()).unwrap();
        assert!(session.trash(&first).is_err());assert_eq!(serde_json::to_vec(session.room.as_ref().unwrap()).unwrap(),before);
        assert_eq!(session.conversation.entries()[0].text,"Текущая комната");
        std::fs::remove_file(path.join("trash")).unwrap();
        session.trash(&first).unwrap();assert_eq!(session.room.as_ref().unwrap().id,second);
        assert_eq!(session.conversation.entries()[0].text,"Текущая комната");
        assert_eq!(session.store.load(&second).unwrap().entries[0].text,"Текущая комната");
        drop(session);cleanup(path);
    }
    #[test]
    fn failed_save_keeps_text_and_prevents_room_switch() {
        let path = std::env::temp_dir().join(format!("sobesednik-session-{:032x}", rand::random::<u128>()));
        let mut session = RoomSession::new(RoomStore::open(path.clone()).unwrap());
        session.create().unwrap();
        let first = session.room.as_ref().unwrap().id.clone();
        std::fs::write(path.join(format!("{first}.json")), b"broken file").unwrap();
        assert!(session.add_utterance("user", "Текст не должен исчезнуть", Instant::now()).is_err());
        assert!(session.create().is_err());
        assert_eq!(session.room.as_ref().unwrap().id, first);
        assert_eq!(session.conversation.entries()[0].text, "Текст не должен исчезнуть");
        assert_eq!(std::fs::read(path.join(format!("{first}.json"))).unwrap(), b"broken file");
        drop(session);
        cleanup(path);
    }
    #[test]
    fn switching_rooms_and_reopening_keeps_separate_full_histories() {
        let path = std::env::temp_dir().join(format!("sobesednik-session-{:032x}", rand::random::<u128>()));
        let mut session = RoomSession::new(RoomStore::open(path.clone()).unwrap());
        assert!(session.add_utterance("user", "Нет комнаты", Instant::now()).is_err());
        session.create().unwrap();
        let first = session.room.as_ref().unwrap().id.clone();
        for i in 0..40 { session.add_utterance("user", &format!("Вопрос {i}"), Instant::now()).unwrap(); }
        session.add_answer(AnswerState { text: "Полный ответ".repeat(1000), left_out: Some("Модель не видела часть разговора".into()), ..Default::default() }).unwrap();
        session.compactor.button_failed();
        session.set_summary("Итог первой комнаты".into(), 41).unwrap();
        assert!(session.compactor.button_may_compress(), "итог получился: сервис снова отвечает");
        session.create().unwrap();
        session.add_utterance("user", "Другая комната", Instant::now()).unwrap();
        session.open(&first).unwrap();
        assert_eq!(session.conversation.entries().len(), 41);
        assert_eq!(session.room.as_ref().unwrap().answer.text, "Полный ответ".repeat(1000));
        assert!(!session.conversation.entries().iter().any(|e| e.text == "Другая комната"));
        drop(session);
        let restored = RoomStore::open(path.clone()).unwrap().load(&first).unwrap();
        assert_eq!(restored.summary_through, 41);
        assert_eq!(restored.entries.len(), 41);
        assert_eq!(restored.answer.left_out.as_deref(), Some("Модель не видела часть разговора"));
        cleanup(path);
    }
    #[test]
    fn recovery_preserves_unsaved_active_memory_before_activating_backup() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());session.create().unwrap();
        let id=session.room.as_ref().unwrap().id.clone();
        session.add_utterance("user","Первая реплика",Instant::now()).unwrap();
        session.add_utterance("user","Вторая реплика",Instant::now()).unwrap();
        let primary=path.join(format!("{id}.json"));std::fs::write(&primary,b"broken primary").unwrap();
        assert!(session.add_utterance("user","Третья несохранённая реплика",Instant::now()).is_err());
        let result=session.recover(&id).unwrap();
        let saved:Room=serde_json::from_slice(&std::fs::read(result.preserved_memory_path.unwrap()).unwrap()).unwrap();
        assert_eq!(saved.entries.len(),3);assert!(saved.entries[2].text.contains("Третья"));
        assert_eq!(std::fs::read(result.preserved_path.unwrap()).unwrap(),b"broken primary");
        assert_eq!(session.conversation.entries().len(),1);assert_eq!(session.room.as_ref().unwrap().id,id);
        assert_eq!(session.store.load(&id).unwrap().entries.len(),1);
        drop(session);cleanup(path);
    }
    #[test]
    fn recovery_of_another_room_saves_current_history_and_preserves_it_on_failure() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());session.create().unwrap();
        let first=session.room.as_ref().unwrap().id.clone();session.add_utterance("user","Первая комната",Instant::now()).unwrap();
        session.create().unwrap();let second=session.room.as_ref().unwrap().id.clone();
        session.add_utterance("user","Вторая комната",Instant::now()).unwrap();
        let first_path=path.join(format!("{first}.json"));std::fs::write(&first_path,b"broken first").unwrap();
        let second_path=path.join(format!("{second}.json"));let second_bytes=std::fs::read(&second_path).unwrap();
        std::fs::write(&second_path,b"broken second").unwrap();
        assert!(session.recover(&first).is_err());assert_eq!(session.room.as_ref().unwrap().id,second);
        assert_eq!(session.conversation.entries()[0].text,"Вторая комната");
        assert_eq!(std::fs::read(&first_path).unwrap(),b"broken first");
        std::fs::write(&second_path,second_bytes).unwrap();
        let result=session.recover(&first).unwrap();assert!(result.preserved_memory_path.is_none());
        assert_eq!(session.room.as_ref().unwrap().id,first);assert_eq!(session.conversation.entries()[0].text,"Первая комната");
        assert_eq!(session.store.load(&second).unwrap().entries[0].text,"Вторая комната");
        drop(session);cleanup(path);
    }
    #[test]
    fn failed_memory_preservation_does_not_restore_or_discard_active_history() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());session.create().unwrap();
        let id=session.room.as_ref().unwrap().id.clone();session.add_utterance("user","Несохранённый контекст",Instant::now()).unwrap();
        let primary=path.join(format!("{id}.json"));std::fs::write(&primary,b"broken primary").unwrap();
        session.room.as_mut().unwrap().summary_through=100;
        assert!(session.recover(&id).unwrap_err().contains("Итоги или память"));assert_eq!(session.conversation.entries().len(),1);
        assert_eq!(std::fs::read(primary).unwrap(),b"broken primary");
        drop(session);cleanup(path);
    }
    #[test]
    fn preparation_belongs_to_the_open_room_and_survives_a_restart() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());session.create().unwrap();
        let id=session.room.as_ref().unwrap().id.clone();
        let prep=RoomPrep{goal:"Собеседование".into(),context:"Резюме".into(),answer_style:"Коротко".into(),terms:"Kafka, Иванов".into()};
        session.set_prep(&id,prep.clone()).unwrap();
        assert!(session.set_prep("0123456789abcdef0123456789abcdef",RoomPrep::default()).unwrap_err().contains("Комната уже сменилась"));
        assert!(session.set_prep(&id,RoomPrep{goal:"я".repeat(501),..prep.clone()}).is_err());
        assert_eq!(session.room.as_ref().unwrap().prep,prep);
        drop(session);
        assert_eq!(RoomStore::open(path.clone()).unwrap().load(&id).unwrap().prep,prep);
        cleanup(path);
    }
    fn chat(number: u8) -> LinkedChat {
        LinkedChat { program: Program::ClaudeCode, id: format!("{number:08}-0000-4000-8000-000000000000"), title: format!("Чат {number}"), project: "shop".into() }
    }
    #[test]
    fn linked_chats_belong_to_the_open_room_and_survive_a_restart() {
        let path = std::env::temp_dir().join(format!("sobesednik-chats-{:032x}", rand::random::<u128>()));
        let mut session = RoomSession::new(RoomStore::open(path.clone()).unwrap());
        session.create().unwrap();
        let first = session.room.as_ref().unwrap().id.clone();
        session.link_chat(&first, chat(1)).unwrap();
        // Another room opened while the first one was on the screen.
        session.create().unwrap();
        assert_eq!(session.link_chat(&first, chat(2)).unwrap_err(), ROOM_CHANGED);
        assert_eq!(session.unlink_chat(&first, Program::ClaudeCode, &chat(1).id).unwrap_err(), ROOM_CHANGED);
        assert!(session.room.as_ref().unwrap().linked_chats.is_empty());
        drop(session);
        assert_eq!(RoomStore::open(path.clone()).unwrap().load(&first).unwrap().linked_chats, [chat(1)]);
        cleanup(path);
    }
    #[test]
    fn a_chat_is_linked_once_and_no_more_than_five() {
        let path = std::env::temp_dir().join(format!("sobesednik-chats-{:032x}", rand::random::<u128>()));
        let mut session = RoomSession::new(RoomStore::open(path.clone()).unwrap());
        session.create().unwrap();
        let id = session.room.as_ref().unwrap().id.clone();
        let titles = |session: &RoomSession| session.room.as_ref().unwrap().linked_chats.iter().map(|chat| chat.title.clone()).collect::<Vec<_>>();
        for number in 1..=5 { session.link_chat(&id, chat(number)).unwrap(); }
        session.link_chat(&id, LinkedChat { title: "Новое имя".into(), ..chat(2) }).unwrap();
        assert_eq!(titles(&session), ["Чат 1", "Новое имя", "Чат 3", "Чат 4", "Чат 5"]);
        assert_eq!(session.link_chat(&id, chat(6)).unwrap_err(), "К комнате можно привязать до 5 чатов. Отвяжи лишний и попробуй ещё раз.");
        // A chat of the other program is another chat, whatever its id is.
        assert!(session.link_chat(&id, LinkedChat { program: Program::Codex, ..chat(1) }).is_err());
        session.unlink_chat(&id, Program::Codex, &chat(3).id).unwrap();
        assert_eq!(titles(&session).len(), 5);
        session.unlink_chat(&id, Program::ClaudeCode, &chat(3).id).unwrap();
        session.link_chat(&id, chat(6)).unwrap();
        assert_eq!(titles(&session), ["Чат 1", "Новое имя", "Чат 4", "Чат 5", "Чат 6"]);
        assert_eq!(session.store.load(&id).unwrap().linked_chats, session.room.as_ref().unwrap().linked_chats);
        drop(session);
        cleanup(path);
    }
    #[test]
    fn a_room_like_the_open_one_takes_its_preparation_chats_and_language_only() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());session.create().unwrap();
        let id=session.room.as_ref().unwrap().id.clone();
        let prep=RoomPrep{goal:"Собеседование".into(),context:"Резюме".into(),answer_style:"По-английски".into(),terms:"Kafka, Иванов".into()};
        session.add_utterance("user","Первый вопрос",Instant::now()).unwrap();
        session.set_language(&id,SpeechLanguage::En).unwrap();session.set_translate(&id,true).unwrap();
        session.set_prep(&id,prep.clone()).unwrap();session.set_summary("Итог".into(),1).unwrap();session.link_chat(&id,chat(1)).unwrap();
        assert!(session.create_like("0123456789abcdef0123456789abcdef").unwrap_err().contains("Комната уже сменилась"));
        session.create_like(&id).unwrap();
        let copy=session.room.clone().unwrap();
        assert_ne!(copy.id,id);
        assert_eq!((copy.prep.clone(),copy.language,copy.translate),(prep.clone(),SpeechLanguage::En,false));
        assert_eq!(copy.linked_chats,[chat(1)]);
        assert!(copy.entries.is_empty()&&copy.summary.is_empty()&&copy.memory.is_empty()&&!copy.pinned);
        assert!(session.conversation.entries().is_empty());
        let original=session.store.load(&id).unwrap();
        assert_eq!((original.entries.len(),original.translate,original.prep),(1,true,prep));
        drop(session);cleanup(path);
    }
    #[test]
    fn every_phrase_is_decoded_with_the_terms_and_the_language_of_the_open_room() {
        let path=std::env::temp_dir().join(format!("sobesednik-session-{:032x}",rand::random::<u128>()));
        let mut session=RoomSession::new(RoomStore::open(path.clone()).unwrap());
        // Without a room only the terms from the settings are left.
        assert_eq!(session.recognition(" SSR, метатеги "),("SSR, метатеги".to_string(),SpeechLanguage::default()));
        session.create().unwrap();
        let id=session.room.as_ref().unwrap().id.clone();
        session.set_prep(&id,RoomPrep{terms:"Kafka\nRedis".into(),..Default::default()}).unwrap();
        session.set_language(&id,SpeechLanguage::En).unwrap();
        assert_eq!(session.recognition("SSR, kafka"),("Kafka, Redis, SSR".to_string(),SpeechLanguage::En));
        drop(session);cleanup(path);
    }
}
