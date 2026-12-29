//! Background compression of a long conversation while listening runs. Only decisions live here:
//! lib.rs sends the parts to a service, and the room session saves the memory into the room.

use crate::connection::PAUSES;
use crate::context::{entry_cost, fixed_len, history_len, memory_budget, shorter_memory, Limits, MemoryCheckpoint, KEEP_LAST};
use crate::core::{RoomPrep, TranscriptEntry};
use crate::providers::{Failure, FailureKind, ProviderId};
use crate::screenshot::{BUDGET_PER_PICTURE, MAX_PER_REQUEST};
use std::collections::HashMap;
use std::sync::{atomic::{AtomicBool, Ordering}, Arc};
use std::time::Instant;

/// With less free space than this no compression starts in the background: the button compresses.
pub const MIN_FREE: usize = 4096;
/// The room an answer keeps for its screenshots: three pictures and the note about them.
pub const SCREENSHOT_RESERVE: usize = MAX_PER_REQUEST * BUDGET_PER_PICTURE + 1000;

/// What `budget` leaves for the history once the task, the preparation, the largest memory and the screenshots have their room.
pub fn free_space(prep: &RoomPrep, entries: usize, budget: usize) -> usize {
    budget.saturating_sub(fixed_len(prep, entries) + memory_budget(budget) + SCREENSHOT_RESERVE)
}

/// How many first entries the memory should cover after a background compression, or None when none should start now.
/// It starts once the history after the memory takes sixty percent of the free space, and keeps verbatim
/// the last entries that fit in a quarter of it, and never fewer than the last `KEEP_LAST`.
/// As many as now: the memory itself is too long and only has to become shorter.
pub fn target(entries: &[TranscriptEntry], memory: &MemoryCheckpoint, prep: &RoomPrep, budget: usize) -> Option<usize> {
    let limits = Limits::of(prep, entries.len(), budget);
    // A memory too long for this model is shortened first, one that no request carries is made anew: see `compress_with`.
    let (long, shorten) = (memory.memory.len() > limits.longest, shorter_memory(memory, limits).is_some());
    let through = if long && !shorten { 0 } else { memory.through };
    // A memory longer than its usual room takes the rest from the history.
    let extra = if long { 0 } else { memory.memory.len().saturating_sub(memory_budget(budget)) };
    let free = free_space(prep, entries.len(), budget).saturating_sub(extra);
    let crowded = |from: usize| history_len(entries, from) * 5 >= free * 3;
    // While the whole history has enough room, an answer goes without a memory that is too long.
    if free < MIN_FREE || !crowded(if long { 0 } else { through }) {
        return None;
    }
    let (mut start, mut tail) = (entries.len(), 0);
    while start > through {
        let cost = entry_cost(entries, start - 1);
        if tail + cost > free / 4 {
            break;
        }
        tail += cost;
        start -= 1;
    }
    let target = start.min(entries.len().saturating_sub(KEEP_LAST));
    // A compression that would not bring the history below the threshold does not begin at all.
    let further = crowded(through) && target > through && !crowded(target);
    if further { Some(target) } else { shorten.then_some(through) }
}

/// One background compression of the open room.
pub struct Job {
    pub provider: ProviderId,
    /// The service takes one request at a time.
    pub alone: bool,
    pub entries: Vec<TranscriptEntry>,
    /// The memory of the room when the job began; `compress_with` shortens one that is too long.
    pub checkpoint: MemoryCheckpoint,
    pub target: usize,
    pub limits: Limits,
    /// Raised by a change of room or connection, by an answer in a service that takes one request at a time and by a refused save.
    pub cancel: Arc<AtomicBool>,
    serial: u64,
}

struct Running {
    serial: u64,
    generation: u64,
    provider: ProviderId,
    cancel: Arc<AtomicBool>,
    room_id: String,
    /// The memory the room must have for the next part to be saved: the one the job began with or its own last part.
    expected: MemoryCheckpoint,
    /// How many first entries the memory will cover.
    target: usize,
}

/// The parts that a silent service failed in a row. The connection has pauses of its own, but a translation that works
/// ends them, and a part that cannot end in time would go again for the whole call: each try spends the limit.
struct Failures {
    provider: ProviderId,
    count: usize,
    /// The next part may go from then on.
    until: Instant,
}

/// Whether a background compression may start, and what its results may change. One job at a time.
#[derive(Default)]
pub struct Compactor {
    /// Listening is on: only then does the subscription go to compressions nobody asked for.
    listening: bool,
    running: Option<Running>,
    failures: Option<Failures>,
    /// Why background compression stopped, until listening starts again or the button saves a memory.
    stopped: Option<String>,
    /// The button compresses itself: no job begins meanwhile.
    button: bool,
    /// The button could not compress: the next answers go without it at once, until a stop would be lifted.
    button_failed: bool,
    /// Changes of connection that hold each service.
    paused: HashMap<ProviderId, usize>,
    /// Changes with the room: a job of an older generation saves nothing.
    generation: u64,
    serial: u64,
}

impl Compactor {
    /// Another room opened, or the open one was deleted: the running job is cancelled and saves nothing.
    pub fn reset(&mut self) {
        if let Some(running) = &self.running {
            running.cancel.store(true, Ordering::Release);
        }
        self.generation += 1;
        self.start_anew();
    }
    /// Listening started or stopped. A start lifts a stop; a stop lets the running request finish and save,
    /// and the job sends no more parts.
    pub fn set_listening(&mut self, listening: bool) {
        self.listening = listening;
        if listening {
            self.start_anew();
        }
    }
    /// Forgets the failures and lifts a stop. A saved memory, of a job or of the button, does it too: compressions work.
    pub fn start_anew(&mut self) {
        self.failures = None;
        self.stopped = None;
        self.button_failed = false;
    }
    /// Listening runs: background compression may spend the subscription.
    pub fn listening(&self) -> bool {
        self.listening
    }
    /// The button compresses itself: no job begins while it does.
    pub fn set_button(&mut self, button: bool) {
        self.button = button;
    }
    /// Whether the button may compress itself: not on a call, where nobody waits a minute for it while the background
    /// compression works beside the answer, and not again after it has failed.
    pub fn button_may_compress(&self) -> bool {
        !self.listening && !self.button_failed
    }
    /// The button could not compress, and the answer goes without it.
    pub fn button_failed(&mut self) {
        self.button_failed = true;
    }
    /// The button could not compress, and answers go without it until it may try again.
    pub fn button_gave_up(&self) -> bool {
        self.button_failed
    }
    /// The next job for `provider` in the room `room_id`, if one may start now.
    #[allow(clippy::too_many_arguments)]
    pub fn next_job(&mut self, room_id: &str, provider: ProviderId, alone: bool, entries: &[TranscriptEntry], memory: MemoryCheckpoint,
        prep: &RoomPrep, budget: usize) -> Option<Job> {
        if !self.listening || self.running.is_some() || self.stopped.is_some() || self.button || self.paused.contains_key(&provider) {
            return None;
        }
        if self.failures.as_ref().is_some_and(|failures| failures.provider == provider && Instant::now() < failures.until) {
            return None;
        }
        let target = target(entries, &memory, prep, budget)?;
        let cancel = Arc::new(AtomicBool::new(false));
        self.serial += 1;
        self.running = Some(Running { serial: self.serial, generation: self.generation, provider, cancel: cancel.clone(),
            room_id: room_id.to_owned(), expected: memory.clone(), target });
        let limits = Limits::of(prep, entries.len(), budget);
        Some(Job { provider, alone, entries: entries.to_vec(), checkpoint: memory, target, limits, cancel, serial: self.serial })
    }
    /// How many first entries of the open room the running job retells. A phrase put among them would count as retold.
    pub fn retelling(&self) -> usize {
        self.running.as_ref().filter(|running| running.generation == self.generation).map_or(0, |running| running.target)
    }
    /// Whether a part of `job` may become the memory of the room `room_id`, whose memory is now `memory_now`:
    /// only over the memory the job began with or its own last part. No: the job is cancelled.
    pub fn may_save(&mut self, job: &Job, room_id: &str, memory_now: &MemoryCheckpoint, checkpoint: &MemoryCheckpoint) -> bool {
        let generation = self.generation;
        let own = self.running.as_mut().filter(|running| running.serial == job.serial && running.generation == generation
            && running.room_id == room_id && running.expected == *memory_now);
        match own {
            Some(running) => {
                running.expected = checkpoint.clone();
                true
            }
            None => {
                job.cancel.store(true, Ordering::Release);
                false
            }
        }
    }
    /// The end of `job`. A refusal stops background compression. After a silence of the service it goes again, with the
    /// pauses of the connection, and one more silence after the last of them stops it. So does a part refused as too long:
    /// the next one is shorter. A job cancelled for a room, a connection or an answer goes again later.
    pub fn finish(&mut self, job: &Job, result: Result<(), Failure>, now: Instant) {
        // The job leaves even from an older generation: otherwise no new one would ever start.
        let Some(running) = self.running.take_if(|running| running.serial == job.serial) else { return };
        if running.generation != self.generation || job.cancel.load(Ordering::Acquire) {
            return;
        }
        let Err(failure) = result else { return };
        let count = self.failures.as_ref().filter(|failures| failures.provider == job.provider).map_or(0, |failures| failures.count);
        let passing = failure.kind == FailureKind::Unavailable || failure.is_too_long();
        match (failure.kind, PAUSES.get(count)) {
            (_, Some(pause)) if passing => self.failures = Some(Failures { provider: job.provider, count: count + 1, until: now + *pause }),
            (FailureKind::Unavailable | FailureKind::Refused, _) => self.stopped = Some(format!("Сжатие заранее остановлено: {}", failure.told())),
            // A lost login and the like: no request goes until the connection works again.
            _ => {}
        }
    }
    /// An answer takes `provider`: its running job is cancelled. So an answer takes a service that hears one request at a time.
    pub fn cancel(&mut self, provider: ProviderId) {
        if let Some(running) = self.running.as_ref().filter(|running| running.provider == provider) {
            running.cancel.store(true, Ordering::Release);
        }
    }
    /// A change of connection needs `provider`: its job is cancelled, and none begins for it until `unpause`.
    pub fn pause(&mut self, provider: ProviderId) {
        *self.paused.entry(provider).or_default() += 1;
        self.cancel(provider);
    }
    pub fn unpause(&mut self, provider: ProviderId) {
        if let Some(count) = self.paused.get_mut(&provider) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.paused.remove(&provider);
            }
        }
    }
    /// What the footer says: a job of the open room is running, or why background compression stopped.
    pub fn view(&self) -> Option<String> {
        if self.running.as_ref().is_some_and(|running| running.generation == self.generation) {
            return Some("Сжимаю начало разговора заранее…".into());
        }
        self.stopped.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{answer_prompt, entry_cost, history_len, memory_budget, ready_prompt, KEEP_LAST};
    const BUDGET: usize = 52_428;
    /// `bytes` letters, ten seconds after the previous entry. The sources take turns, so each entry is a block.
    fn said(index: usize, bytes: usize) -> TranscriptEntry {
        let at = chrono::DateTime::parse_from_rfc3339("2026-12-08T10:00:00Z").unwrap() + chrono::Duration::seconds(index as i64 * 10);
        TranscriptEntry { id: index.to_string(), source: if index % 2 == 0 { "microphone" } else { "system" }.into(),
            text: "a".repeat(bytes), at: at.to_rfc3339(), ..Default::default() }
    }
    fn none() -> MemoryCheckpoint { MemoryCheckpoint { memory: String::new(), through: 0 } }

    #[test]
    fn a_compression_starts_at_sixty_percent_and_keeps_a_quarter_verbatim() {
        let prep = RoomPrep::default();
        let mut entries = Vec::new();
        let at = loop {
            entries.push(said(entries.len(), 150));
            let (free, unsent) = (free_space(&prep, entries.len(), BUDGET), history_len(&entries, 0));
            match target(&entries, &none(), &prep, BUDGET) {
                None => assert!(unsent * 5 < free * 3, "{unsent} из {free}"),
                Some(at) => { assert!(unsent * 5 >= free * 3); break at; }
            }
        };
        let free = free_space(&prep, entries.len(), BUDGET);
        let tail: usize = (at..entries.len()).map(|index| entry_cost(&entries, index)).sum();
        assert!(tail <= free / 4 && tail + entry_cost(&entries, at - 1) > free / 4, "{tail} из {free}");
        assert!(at <= entries.len() - KEEP_LAST);
        let compressed = MemoryCheckpoint { memory: "Память".into(), through: at };
        assert_eq!(target(&entries, &compressed, &prep, BUDGET), None, "после сжатия новое не начинается");
    }
    #[test]
    fn the_answer_still_fits_while_a_compression_runs() {
        let prep = RoomPrep { context: "Резюме".repeat(200), ..Default::default() };
        // Room for an answer with three screenshots.
        let room = BUDGET - SCREENSHOT_RESERVE;
        // The background compression begins at sixty percent: the answer fits as it is.
        let mut entries = Vec::new();
        while target(&entries, &none(), &prep, BUDGET).is_none() { entries.push(said(entries.len(), 150)); }
        assert!(ready_prompt(&entries, &none(), room, false, &prep).is_some());
        // Later in the call: the oldest entries are in the largest memory allowed, the rest fill all the free space.
        let entries: Vec<_> = (0..400).map(|index| said(index, 150)).collect();
        let free = free_space(&prep, entries.len(), BUDGET);
        let through = (0..entries.len()).find(|&from| history_len(&entries, from) <= free).unwrap();
        let memory = MemoryCheckpoint { memory: "п".repeat(memory_budget(BUDGET) / 2), through };
        assert!(answer_prompt(&entries, "", 0, room, &prep).is_err(), "вся история уже не помещается");
        assert!(ready_prompt(&entries, &memory, room, false, &prep).is_some(), "память не отброшена ради снимков");
    }
    #[test]
    fn a_compression_that_cannot_get_below_the_threshold_never_starts() {
        let prep = RoomPrep::default();
        let free = free_space(&prep, 41, BUDGET);
        // A pasted document among the last eight entries: compressing everything before them would not help.
        let mut entries: Vec<_> = (0..40).map(|index| said(index, 150)).collect();
        entries.push(said(40, free * 3 / 5));
        assert!(history_len(&entries, 0) * 5 >= free * 3);
        assert_eq!(target(&entries, &none(), &prep, BUDGET), None);
        // Eight more entries: now the document goes into the memory, and the last eight stay as they are.
        entries.extend((41..49).map(|index| said(index, 150)));
        assert_eq!(target(&entries, &none(), &prep, BUDGET), Some(41));
    }
    #[test]
    fn a_memory_too_big_for_a_smaller_model_is_shortened_and_loses_no_entry() {
        let prep = RoomPrep::default();
        let entries: Vec<_> = (0..200).map(|index| said(index, 150)).collect();
        let memory = |bytes: usize, through: usize| MemoryCheckpoint { memory: "x".repeat(bytes), through };
        assert_eq!(target(&entries, &memory(14_000, 190), &prep, BUDGET), None, "под большой бюджет память помещается, а после неё лишь 10 реплик");
        // Only the memory is too long: it is shortened, and no entry is compressed again.
        for through in [190, 200] { assert_eq!(target(&entries, &memory(14_000, through), &prep, 29_000), Some(through)); }
        // The entries after it take too much room as well: they go into it too, as into a usual one.
        let usual = target(&entries, &memory(1_000, 100), &prep, 29_000);
        assert!(usual.is_some_and(|target| target > 100));
        assert_eq!(target(&entries, &memory(14_000, 100), &prep, 29_000), usual);
        // While the whole history has enough room, an answer goes without such a memory.
        assert_eq!(target(&entries[..12], &memory(14_000, 5), &prep, 29_000), None);
        // No request carries it to the model: it is made anew from the first entry.
        assert!(target(&entries, &none(), &prep, 29_000).is_some());
        assert_eq!(target(&entries, &memory(29_000, 190), &prep, 29_000), target(&entries, &none(), &prep, 29_000));
    }
    #[test]
    fn a_memory_longer_than_usual_leaves_less_room_before_the_next_compression() {
        let prep = RoomPrep::default();
        let entries: Vec<_> = (0..200).map(|index| said(index, 150)).collect();
        let starts = |bytes: usize| (0..200).rev().find(|through| target(&entries, &MemoryCheckpoint { memory: "x".repeat(bytes), through: *through }, &prep, BUDGET).is_some()).unwrap();
        let (usual, long) = (starts(memory_budget(BUDGET)), starts(memory_budget(BUDGET) + 10_000));
        let taken = |through: usize| history_len(&entries, through);
        // Ten thousand bytes of memory more, and it starts six thousand bytes of history sooner: sixty percent of them.
        assert!((5_500..6_500).contains(&(taken(usual) - taken(long))), "{} и {}", taken(usual), taken(long));
    }
    #[test]
    fn no_compression_when_the_preparation_leaves_no_room() {
        let prep = RoomPrep { context: "я".repeat(8000), ..Default::default() };
        let entries: Vec<_> = (0..300).map(|index| said(index, 150)).collect();
        assert!(free_space(&prep, entries.len(), 40_000) < MIN_FREE);
        assert_eq!(target(&entries, &none(), &prep, 40_000), None);
    }

    const ROOM: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";
    fn listening() -> (Compactor, Vec<TranscriptEntry>) {
        let mut compactor = Compactor::default();
        compactor.set_listening(true);
        (compactor, (0..200).map(|index| said(index, 150)).collect())
    }
    fn job(compactor: &mut Compactor, entries: &[TranscriptEntry], provider: ProviderId) -> Option<Job> {
        compactor.next_job(ROOM, provider, false, entries, none(), &RoomPrep::default(), BUDGET)
    }
    fn memory(text: &str, through: usize) -> MemoryCheckpoint { MemoryCheckpoint { memory: text.into(), through } }
    fn silent() -> Failure { Failure::unavailable("Claude Code не завершил ответ за 120 секунд") }
    fn pause_over(compactor: &mut Compactor) {
        if let Some(failures) = &mut compactor.failures { failures.until = Instant::now(); }
    }

    #[test]
    fn a_compression_needs_listening_and_runs_one_at_a_time() {
        let (mut compactor, entries) = listening();
        assert!(job(&mut Compactor::default(), &entries, ProviderId::Claude).is_none(), "без расшифровки сжатие не начинается");
        let first = job(&mut compactor, &entries, ProviderId::Claude).expect("история перешла порог");
        assert_eq!(first.target, target(&entries, &none(), &RoomPrep::default(), BUDGET).unwrap());
        assert_eq!(compactor.view().as_deref(), Some("Сжимаю начало разговора заранее…"));
        assert!(job(&mut compactor, &entries, ProviderId::Claude).is_none(), "второе сжатие не начинается");
        compactor.finish(&first, Ok(()), Instant::now());
        assert_eq!(compactor.view(), None);
        compactor.set_button(true);
        assert!(job(&mut compactor, &entries, ProviderId::Claude).is_none(), "кнопка сжимает сама");
        compactor.set_button(false);
        assert!(job(&mut compactor, &entries, ProviderId::Claude).is_some());
    }
    #[test]
    fn a_refusal_stops_the_compression_until_listening_starts_again() {
        let (mut compactor, entries) = listening();
        let running = job(&mut compactor, &entries, ProviderId::Claude).unwrap();
        let refusal = Failure { said: Some("Insufficient balance".into()), ..Failure::refused("Кончились деньги на счёте") };
        compactor.finish(&running, Err(refusal), Instant::now());
        let stopped = Some("Сжатие заранее остановлено: Кончились деньги на счёте. Ответ сервиса: Insufficient balance".to_string());
        assert_eq!(compactor.view(), stopped);
        assert!(job(&mut compactor, &entries, ProviderId::Claude).is_none());
        compactor.set_listening(false);
        assert_eq!(compactor.view(), stopped, "надпись остаётся до нового включения расшифровки");
        compactor.set_listening(true);
        assert_eq!(compactor.view(), None);
        assert!(job(&mut compactor, &entries, ProviderId::Claude).is_some());
    }
    #[test]
    fn a_part_that_fails_every_time_takes_its_own_pauses_and_then_stops_the_compression() {
        let (mut compactor, entries) = listening();
        for pause in PAUSES {
            let (running, now) = (job(&mut compactor, &entries, ProviderId::Claude).expect("сжатие пробует снова"), Instant::now());
            compactor.finish(&running, Err(silent()), now);
            assert_eq!(compactor.view(), None);
            assert_eq!(compactor.failures.as_ref().unwrap().until, now + pause);
            assert!(job(&mut compactor, &entries, ProviderId::Claude).is_none(), "перевод уже идёт, а у сжатия своя пауза");
            pause_over(&mut compactor);
        }
        let running = job(&mut compactor, &entries, ProviderId::Claude).unwrap();
        compactor.finish(&running, Err(silent()), Instant::now());
        assert_eq!(compactor.view().as_deref(), Some("Сжатие заранее остановлено: Claude Code не завершил ответ за 120 секунд"));
        pause_over(&mut compactor);
        assert!(job(&mut compactor, &entries, ProviderId::Claude).is_none());
        compactor.set_listening(true);
        let (running, now) = (job(&mut compactor, &entries, ProviderId::Claude).expect("начало расшифровки снимает остановку"), Instant::now());
        compactor.finish(&running, Err(silent()), now);
        assert_eq!((compactor.view(), compactor.failures.as_ref().unwrap().until), (None, now + PAUSES[0]));
        compactor.reset();
        assert!(job(&mut compactor, &entries, ProviderId::Claude).is_some(), "другая комната паузу не ждёт");
    }
    #[test]
    fn a_part_that_works_and_another_service_start_the_pauses_anew() {
        let (mut compactor, entries) = listening();
        let fails = |compactor: &mut Compactor, provider| {
            let (running, now) = (job(compactor, &entries, provider).unwrap(), Instant::now());
            compactor.finish(&running, Err(silent()), now);
            let pause = compactor.failures.as_ref().unwrap().until - now;
            pause_over(compactor);
            pause
        };
        assert_eq!([fails(&mut compactor, ProviderId::Claude), fails(&mut compactor, ProviderId::Claude)], PAUSES[..2]);
        assert_eq!(fails(&mut compactor, ProviderId::Chatgpt), PAUSES[0], "у другого сервиса свой счёт");
        fails(&mut compactor, ProviderId::Chatgpt);
        compactor.start_anew();
        assert_eq!(fails(&mut compactor, ProviderId::Chatgpt), PAUSES[0]);
        // The pause of one service does not hold another.
        let running = job(&mut compactor, &entries, ProviderId::Chatgpt).unwrap();
        compactor.finish(&running, Err(silent()), Instant::now());
        assert!(job(&mut compactor, &entries, ProviderId::Chatgpt).is_none());
        assert!(job(&mut compactor, &entries, ProviderId::Claude).is_some());
    }
    #[test]
    fn a_silent_service_does_not_stop_the_compression() {
        let (mut compactor, entries) = listening();
        for failure in [Failure::unavailable("Не удалось соединиться с ChatGPT"), Failure::signed_out("Вход истёк")] {
            let running = job(&mut compactor, &entries, ProviderId::Chatgpt).expect("сжатие начинается снова");
            compactor.finish(&running, Err(failure), Instant::now());
            assert_eq!(compactor.view(), None);
            pause_over(&mut compactor);
        }
        assert!(job(&mut compactor, &entries, ProviderId::Chatgpt).is_some());
    }
    #[test]
    fn a_cancelled_compression_is_no_refusal() {
        let (mut compactor, entries) = listening();
        let running = job(&mut compactor, &entries, ProviderId::Antigravity).unwrap();
        compactor.cancel(ProviderId::Claude);
        assert!(!running.cancel.load(Ordering::Acquire), "отмена у другого сервиса его не трогает");
        compactor.cancel(ProviderId::Antigravity);
        assert!(running.cancel.load(Ordering::Acquire));
        // A program that is stopped half way may call it a refusal.
        compactor.finish(&running, Err(Failure::refused("Antigravity не завершил ответ")), Instant::now());
        assert_eq!(compactor.view(), None);
        assert!(job(&mut compactor, &entries, ProviderId::Antigravity).is_some(), "сжатие продолжится позже");
    }
    #[test]
    fn a_change_of_connection_holds_the_compression_until_it_ends() {
        let (mut compactor, entries) = listening();
        let running = job(&mut compactor, &entries, ProviderId::Claude).unwrap();
        compactor.pause(ProviderId::Claude);
        assert!(running.cancel.load(Ordering::Acquire));
        compactor.finish(&running, Err(Failure::cancelled()), Instant::now());
        assert!(job(&mut compactor, &entries, ProviderId::Claude).is_none(), "пока меняется подключение, сжатие не начинается");
        compactor.unpause(ProviderId::Claude);
        assert!(job(&mut compactor, &entries, ProviderId::Claude).is_some());
    }
    #[test]
    fn a_summary_lands_only_over_the_memory_it_started_from() {
        let (mut compactor, entries) = listening();
        let running = job(&mut compactor, &entries, ProviderId::Claude).unwrap();
        assert!(compactor.may_save(&running, ROOM, &none(), &memory("Память 1", 50)));
        assert!(compactor.may_save(&running, ROOM, &memory("Память 1", 50), &memory("Память 2", 90)), "следующая часть ложится поверх своей");
        assert!(!compactor.may_save(&running, ROOM, &memory("Память кнопки", 120), &memory("Память 3", 130)), "более новую память не затирает");
        assert!(running.cancel.load(Ordering::Acquire), "отказ останавливает и запросы");
        compactor.finish(&running, Err(Failure::cancelled()), Instant::now());
        let running = job(&mut compactor, &entries, ProviderId::Claude).unwrap();
        assert!(!compactor.may_save(&running, OTHER, &none(), &memory("Память 1", 50)), "в другую комнату не попадает");
    }
    #[test]
    fn a_room_change_drops_the_running_compression_and_a_stop_of_listening_does_not() {
        let (mut compactor, entries) = listening();
        let running = job(&mut compactor, &entries, ProviderId::Claude).unwrap();
        compactor.set_listening(false);
        assert!(!running.cancel.load(Ordering::Acquire), "идущий запрос дорабатывает");
        assert!(compactor.may_save(&running, ROOM, &none(), &memory("Память 1", 50)));
        compactor.finish(&running, Ok(()), Instant::now());
        assert!(job(&mut compactor, &entries, ProviderId::Claude).is_none(), "новые запросы не начинаются");
        compactor.set_listening(true);
        let running = job(&mut compactor, &entries, ProviderId::Claude).unwrap();
        compactor.reset();
        assert!(running.cancel.load(Ordering::Acquire));
        assert!(!compactor.may_save(&running, ROOM, &none(), &memory("Память 1", 50)));
        assert!(job(&mut compactor, &entries, ProviderId::Claude).is_none(), "старый запрос ещё идёт");
        compactor.finish(&running, Ok(()), Instant::now());
        assert_eq!(compactor.view(), None);
        assert!(job(&mut compactor, &entries, ProviderId::Claude).is_some(), "конец старого задания освобождает место новому");
    }
    #[test]
    fn a_part_refused_as_too_long_does_not_stop_the_background() {
        let (mut compactor, entries) = listening();
        let running = job(&mut compactor, &entries, ProviderId::Chatgpt).unwrap();
        compactor.finish(&running, Err(Failure::too_long()), Instant::now());
        assert_eq!(compactor.view(), None, "следующая часть будет короче");
        pause_over(&mut compactor);
        assert!(job(&mut compactor, &entries, ProviderId::Chatgpt).is_some());
    }

    #[test]
    fn the_button_compresses_only_without_listening_and_not_again_after_a_failure() {
        let mut compactor = Compactor::default();
        assert!(compactor.button_may_compress());
        // On a call nobody waits a minute for a compression: the background one works beside the answer.
        compactor.set_listening(true);
        assert!(!compactor.button_may_compress());
        compactor.set_listening(false);
        assert!(compactor.button_may_compress());
        // Whatever makes background compression start anew lets the button try again.
        let anew: [fn(&mut Compactor); 3] = [Compactor::reset, Compactor::start_anew, |compactor| { compactor.set_listening(true); compactor.set_listening(false); }];
        for lift in anew {
            compactor.button_failed();
            assert!(!compactor.button_may_compress());
            compactor.set_listening(false);
            assert!(!compactor.button_may_compress(), "конец расшифровки ничего не меняет");
            lift(&mut compactor);
            assert!(compactor.button_may_compress());
        }
    }
}
