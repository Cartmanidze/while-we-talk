//! The state of each service: what the window shows, when to try again and why a translation waits.
//! Only the rules live here: lib.rs runs the checks and the requests and tells how they ended.

use crate::core::ProviderState;
use crate::providers::{ExtraUsage, Failure, FailureKind, ProviderId};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{atomic::{AtomicBool, Ordering}, Arc};
use std::time::{Duration, Instant};

/// How long a silent service is left alone before the next try. The last pause repeats.
pub const PAUSES: [Duration; 4] = [Duration::from_secs(5), Duration::from_secs(15), Duration::from_secs(60), Duration::from_secs(300)];
/// A list of models older than this is loaded anew when the window opens.
pub const LIST_AGE: Duration = Duration::from_secs(3600);
/// A login that ends soon is renewed by a check, not more often than this.
const RENEWAL_PAUSE: Duration = Duration::from_secs(60);
/// So many pauses a phrase waits for its translation; later it is missed and waits for the button.
const PAUSES_IN_QUEUE: usize = 2;

/// The one state of a service that the window shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase { Working, Checking, Unavailable, Limits, ExtraUsage, Model, Auth, #[default] SignedOut, Missing, Unsuitable }
impl Phase {
    /// The answer button may be pressed: the service works, or a try will show whether it does.
    pub fn can_answer(self) -> bool { matches!(self, Self::Working | Self::Checking | Self::Unavailable) }
}

/// Why translation waits for its service. Without `keep_queue` the queue becomes missed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wait { pub text: Option<String>, pub keep_queue: bool }

/// One check on its way. The end of an older one never closes a newer one.
#[derive(Clone)]
pub struct Check {
    pub cancel: Arc<AtomicBool>,
    /// The person asked for it.
    pub by_hand: bool,
    serial: u64,
}

/// What is wrong with a service. `by_request`: the service said it to a request, and no check found it.
/// `counted`: its pause is already chosen, a request that fails beside it adds none.
struct Trouble { failure: Failure, by_request: bool, counted: bool }

/// What is known about the connection of one service besides its card.
#[derive(Default)]
pub struct Link {
    trouble: Option<Trouble>,
    /// The tries that failed in a row.
    count: usize,
    going: Option<Check>,
    serial: u64,
    /// A check ended since the start or since `start_over`.
    checked: bool,
    checks: u64,
    listed_at: Option<Instant>,
    due: Option<Instant>,
    /// `due` is the end of a pause: a request that succeeds makes it needless.
    due_by_pause: bool,
    renewed_at: Option<Instant>,
}
impl Link {
    pub fn check_started(&mut self, by_hand: bool) -> Check {
        self.cancel_check();
        if by_hand { self.count = 0; }
        self.set_due(None);
        self.serial += 1;
        let check = Check { cancel: Arc::new(AtomicBool::new(false)), by_hand, serial: self.serial };
        self.going = Some(check.clone());
        check
    }
    pub fn cancel_check(&mut self) {
        if let Some(going) = &self.going { going.cancel.store(true, Ordering::Release); }
    }
    /// True: the result differs from the last one, so the journal writes it.
    pub fn check_done(&mut self, check: &Check, result: Result<(), &Failure>, now: Instant) -> bool {
        let Some(going) = self.going.take_if(|going| going.serial == check.serial) else { return false };
        match result.map_err(|failure| failure.kind) {
            Err(FailureKind::Cancelled) => { self.set_due(Some(now)); return false; }
            Err(FailureKind::AccountChanged) => { self.start_over(Some(now)); return true; }
            _ => {}
        }
        let known = |link: &Self| (link.checked, link.trouble.as_ref().map(|trouble| trouble.failure.clone()));
        let before = known(self);
        self.checked = true;
        self.checks += 1;
        // Whoever asked for a check while this one went has it.
        self.set_due(None);
        if result.is_ok() { self.listed_at = Some(now); }
        // The service itself refused the login: a check in the background may still see it and knows no better.
        let refused = |trouble: &Trouble| trouble.by_request && matches!(trouble.failure.kind, FailureKind::SignedOut | FailureKind::Unsuitable);
        if !going.by_hand && self.trouble.as_ref().is_some_and(refused) { return false; }
        match result {
            Ok(()) => {
                // Without a network the check of Claude passes all the same, so only a request ends the count of a request.
                if self.trouble.as_ref().is_some_and(|trouble| !trouble.by_request) { self.count = 0; }
                self.trouble = None;
            }
            Err(failure) => {
                self.trouble = Some(Trouble { failure: failure.clone(), by_request: false, counted: true });
                if failure.kind == FailureKind::Unavailable { self.pause(now); }
            }
        }
        before != known(self)
    }
    pub fn request_done(&mut self, result: Result<(), &Failure>, now: Instant) {
        let Err(failure) = result else {
            self.trouble = None;
            self.count = 0;
            if self.due_by_pause { self.set_due(None); }
            return;
        };
        match failure.kind {
            // Nothing is wrong with the service.
            FailureKind::Cancelled | FailureKind::Refused => return,
            FailureKind::AccountChanged => return self.start_over(Some(now)),
            FailureKind::Unavailable if self.trouble.as_ref().is_some_and(|trouble| trouble.counted) => return,
            FailureKind::Unavailable => self.pause(now),
            FailureKind::SignedOut | FailureKind::Unsuitable | FailureKind::Missing => self.set_due(None),
        }
        self.trouble = Some(Trouble { failure: failure.clone(), by_request: !failure.by_check, counted: true });
    }
    /// Claude Code repeats a request by itself: shown at once, not counted as a pause. The check after it finds the
    /// service again if the request is stopped before its end.
    pub fn retrying(&mut self, reason: &str, now: Instant) {
        if self.trouble.is_some() { return; }
        self.trouble = Some(Trouble { failure: Failure::unavailable(reason), by_request: true, counted: false });
        self.pause_until(now + PAUSES[0]);
    }
    /// The repeated request got through, long before its end: what `retrying` showed is over.
    pub fn resumed(&mut self) {
        if self.trouble.as_ref().is_none_or(|trouble| trouble.counted) { return; }
        self.trouble = None;
        if self.due_by_pause { self.set_due(None); }
    }
    /// «Получить ответ», «Продолжить», «Перевести»: the pauses start anew, a silent service is checked at once.
    pub fn tried_by_hand(&mut self, now: Instant) {
        self.count = 0;
        if self.trouble.as_ref().is_some_and(|trouble| trouble.failure.kind == FailureKind::Unavailable) { self.set_due(Some(now)); }
    }
    /// Checks what does not work, for the person may have signed in elsewhere, and a list that is old.
    pub fn window_opened(&mut self, provider: ProviderId, card: &ProviderState, now: Instant) {
        let phase = self.phase(provider, card);
        if self.going.is_some() || phase == Phase::Auth || nothing_to_check(provider, card) { return; }
        let fresh = self.listed_at.is_some_and(|at| now.duration_since(at) <= LIST_AGE);
        if phase != Phase::Working || !fresh { self.set_due(Some(now)); }
    }
    pub fn check_now(&mut self, now: Instant) { self.set_due(Some(now)); }
    /// The login ends soon: a check renews it, so that an answer does not wait. A service in trouble has its own pauses.
    pub fn login_ends(&mut self, now: Instant) {
        let lately = self.renewed_at.is_some_and(|at| now.duration_since(at) < RENEWAL_PAUSE);
        if self.trouble.is_some() || lately { return; }
        self.renewed_at = Some(now);
        self.check_now(now);
    }
    /// Another login or another program: everything known is forgotten. None: signed out, nothing to check.
    pub fn start_over(&mut self, check_at: Option<Instant>) {
        self.cancel_check();
        *self = Self { serial: self.serial, checks: self.checks, due: check_at, ..Self::default() };
    }
    pub fn due(&self) -> Option<Instant> { self.due }
    /// How many checks ended with a result.
    pub fn checks(&self) -> u64 { self.checks }
    pub fn phase(&self, provider: ProviderId, card: &ProviderState) -> Phase {
        let trouble = self.trouble.as_ref().map(|trouble| trouble.failure.kind);
        if card.auth_pending { return Phase::Auth; }
        if self.going.as_ref().is_some_and(|going| going.by_hand) { return Phase::Checking; }
        match trouble {
            Some(FailureKind::Missing) => return Phase::Missing,
            // Only a check leaves a refusal here: a request that is refused says nothing about the service.
            Some(FailureKind::Unsuitable | FailureKind::Refused) => return Phase::Unsuitable,
            Some(FailureKind::SignedOut) => return Phase::SignedOut,
            _ => {}
        }
        if nothing_to_check(provider, card) { return Phase::SignedOut; }
        if !self.checked { return Phase::Checking; }
        if card.extra_usage == ExtraUsage::On { return Phase::ExtraUsage; }
        if trouble == Some(FailureKind::Unavailable) { return Phase::Unavailable; }
        if provider != ProviderId::Antigravity && !card.budget_confirmed { return Phase::Limits; }
        if !card.models.iter().any(|model| Some(&model.id) == card.selected_model.as_ref()) { return Phase::Model; }
        Phase::Working
    }
    pub fn reason(&self) -> Option<String> { self.trouble.as_ref().map(|trouble| trouble.failure.told()) }
    /// `name`: what the person calls the service. `own_model`: translation has a model of its own.
    pub fn wait(&self, name: &str, provider: ProviderId, phase: Phase, own_model: bool) -> Option<Wait> {
        let (text, keep_queue) = match phase {
            // Paid use that is on refuses the request itself, with words of its own.
            Phase::Working | Phase::ExtraUsage => return None,
            Phase::Model if own_model => return None,
            Phase::Checking => (None, true),
            Phase::Auth => (Some("Перевод ждёт: открыта страница входа".into()), true),
            Phase::Unavailable => (Some(format!("Перевод ждёт: {name} не отвечает")), self.count <= PAUSES_IN_QUEUE),
            Phase::SignedOut if matches!(provider, ProviderId::Api(_)) => (Some(format!("Перевод ждёт: {name} не принимает ключ")), false),
            Phase::SignedOut => (Some(format!("Перевод ждёт: нужен вход в {name}")), false),
            Phase::Limits if provider == ProviderId::Chatgpt => (Some("Перевод ждёт: осталось проверить лимит".into()), false),
            Phase::Limits => (Some("Перевод ждёт: осталось проверить доплату".into()), false),
            Phase::Missing => (Some(format!("Перевод ждёт: {name} не найден")), false),
            Phase::Model => (Some("Перевод ждёт: выбери модель".into()), false),
            Phase::Unsuitable => (Some(format!("Перевод ждёт. {}", self.reason().unwrap_or_default())), false),
        };
        Some(Wait { text, keep_queue })
    }
    fn pause(&mut self, now: Instant) {
        let pause = PAUSES[self.count.min(PAUSES.len() - 1)];
        self.count += 1;
        self.pause_until(now + pause);
    }
    fn pause_until(&mut self, end: Instant) {
        self.due = Some(end);
        self.due_by_pause = true;
    }
    fn set_due(&mut self, due: Option<Instant>) {
        self.due = due;
        self.due_by_pause = false;
    }
}

/// Without a login or a key that can be read there is nothing to check a service with. The others look for a login themselves.
fn nothing_to_check(provider: ProviderId, card: &ProviderState) -> bool {
    matches!(provider, ProviderId::Chatgpt | ProviderId::Api(_)) && !card.connected
}

/// What is known about the connection of each service.
#[derive(Default)]
pub struct Links(HashMap<ProviderId, Link>);
impl Links {
    pub fn of(&mut self, provider: ProviderId) -> &mut Link { self.0.entry(provider).or_default() }
    /// The service is gone: its check stops, and nothing is known about it.
    pub fn forget(&mut self, provider: ProviderId) {
        if let Some(mut link) = self.0.remove(&provider) { link.cancel_check(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::UiModel;
    use ProviderId::*;
    fn silent() -> Failure { Failure::unavailable("Нет связи с Claude") }
    /// Signed in, the limit is confirmed, the chosen model is in the list.
    fn ready() -> ProviderState {
        ProviderState {
            connected: true, budget_confirmed: true, selected_model: Some("m".into()),
            models: vec![UiModel { id: "m".into(), name: "M".into(), ..Default::default() }], ..Default::default()
        }
    }
    /// A check from its beginning to its end.
    fn check(link: &mut Link, by_hand: bool, result: Result<(), Failure>, now: Instant) -> bool {
        let check = link.check_started(by_hand);
        link.check_done(&check, result.as_ref().map(|_| ()), now)
    }
    #[test]
    fn without_a_network_the_pauses_grow_though_the_checks_pass() {
        let (now, mut link) = (Instant::now(), Link::default());
        check(&mut link, false, Ok(()), now);
        for pause in [5, 15, 60, 300, 300] {
            link.request_done(Err(&silent()), now);
            assert_eq!((link.phase(Claude, &ready()), link.due()), (Phase::Unavailable, Some(now + Duration::from_secs(pause))));
            check(&mut link, false, Ok(()), now);
            assert_eq!(link.phase(Claude, &ready()), Phase::Working);
        }
        link.request_done(Ok(()), now);
        link.request_done(Err(&silent()), now);
        assert_eq!(link.due(), Some(now + Duration::from_secs(5)), "удачный запрос начал счёт заново");
    }
    #[test]
    fn a_silence_found_by_checks_is_forgotten_after_a_good_one() {
        let (now, mut link) = (Instant::now(), Link::default());
        for pause in [5, 15, 60] { check(&mut link, false, Err(silent()), now); assert_eq!(link.due(), Some(now + Duration::from_secs(pause))); }
        check(&mut link, false, Ok(()), now);
        assert_eq!(link.due(), None);
        check(&mut link, false, Err(silent()), now);
        assert_eq!(link.due(), Some(now + Duration::from_secs(5)));
        link.tried_by_hand(now);
        assert_eq!(link.due(), Some(now), "кнопка пробует сразу");
        for _ in 0..3 { check(&mut link, false, Err(silent()), now); }
        check(&mut link, true, Err(silent()), now);
        assert_eq!(link.due(), Some(now + Duration::from_secs(5)), "«Проверить сейчас» начинает счёт заново");
    }
    #[test]
    fn requests_that_fail_together_take_one_pause() {
        let (now, mut link) = (Instant::now(), Link::default());
        check(&mut link, false, Ok(()), now);
        link.retrying("Нет связи с Claude", now);
        assert_eq!((link.phase(Claude, &ready()), link.due()), (Phase::Unavailable, Some(now + Duration::from_secs(5))), "видно сразу, до конца запроса");
        link.retrying("Сервер Claude перегружен", now + Duration::from_secs(3));
        assert_eq!(link.due(), Some(now + Duration::from_secs(5)), "новый повтор проверку не отодвигает");
        link.request_done(Err(&silent()), now);
        link.request_done(Err(&silent()), now + Duration::from_secs(1));
        assert_eq!(link.due(), Some(now + Duration::from_secs(5)));
    }
    #[test]
    fn a_request_that_works_ends_the_trouble_but_not_a_check_somebody_asked_for() {
        let (now, mut link) = (Instant::now(), Link::default());
        check(&mut link, false, Ok(()), now);
        link.retrying("Нет связи с Claude", now);
        link.request_done(Ok(()), now);
        assert_eq!((link.phase(Claude, &ready()), link.due()), (Phase::Working, None), "повтор внутри запроса удался");
        link.check_now(now);
        link.request_done(Ok(()), now);
        assert_eq!(link.due(), Some(now));
        // A refusal is about the request, not about the service.
        link.request_done(Err(&Failure::refused("Кончился лимит")), now);
        assert_eq!((link.phase(Claude, &ready()), link.due()), (Phase::Working, Some(now)));
    }
    #[test]
    fn a_repeat_that_got_through_ends_the_trouble_at_once() {
        let (now, mut link) = (Instant::now(), Link::default());
        check(&mut link, false, Ok(()), now);
        link.retrying("Нет связи с Claude", now);
        link.resumed();
        assert_eq!((link.phase(Claude, &ready()), link.due()), (Phase::Working, None), "перевод не ждёт конца сжатия");
        // What a request found out at its end stays.
        link.request_done(Err(&silent()), now);
        link.resumed();
        assert_eq!((link.phase(Claude, &ready()), link.due()), (Phase::Unavailable, Some(now + Duration::from_secs(5))));
    }
    #[test]
    fn a_login_that_the_check_before_a_request_missed_is_found_by_the_next_check() {
        for failure in [Failure::signed_out("Вход не выполнен"), Failure::unsuitable("Вход по ключу")] {
            let (now, mut link) = (Instant::now(), Link::default());
            check(&mut link, false, Ok(()), now);
            link.request_done(Err(&failure.seen_by_check()), now);
            assert!(matches!(link.phase(Claude, &ready()), Phase::SignedOut | Phase::Unsuitable) && link.due().is_none());
            // The person signs in in a terminal and opens the window.
            link.window_opened(Claude, &ready(), now);
            assert_eq!(link.due(), Some(now));
            check(&mut link, false, Ok(()), now);
            assert_eq!(link.phase(Claude, &ready()), Phase::Working);
        }
    }
    #[test]
    fn a_login_refused_by_a_request_is_not_lifted_in_the_background() {
        for failure in [Failure::signed_out("Вход истёк"), Failure::unsuitable("Не подходит")] {
            let (now, mut link) = (Instant::now(), Link::default());
            check(&mut link, false, Ok(()), now);
            link.retrying("Нет связи с Claude", now);
            link.request_done(Err(&failure), now);
            assert_eq!(link.due(), None, "проверка после повтора уже не нужна");
            let refused = link.phase(Claude, &ready());
            check(&mut link, false, Ok(()), now);
            check(&mut link, false, Err(silent()), now);
            assert_eq!((link.phase(Claude, &ready()), link.due()), (refused, None));
            check(&mut link, true, Ok(()), now);
            assert_eq!(link.phase(Claude, &ready()), Phase::Working);
            // Found by a check, it goes with the next check.
            check(&mut link, false, Err(failure), now);
            check(&mut link, false, Ok(()), now);
            assert_eq!(link.phase(Claude, &ready()), Phase::Working);
        }
    }
    #[test]
    fn each_state_of_the_card_has_its_phase() {
        let (now, mut link) = (Instant::now(), Link::default());
        assert_eq!(link.phase(Claude, &ProviderState::default()), Phase::Checking, "до первой проверки");
        assert_eq!(link.phase(Chatgpt, &ProviderState::default()), Phase::SignedOut, "входа нет, проверять нечего");
        check(&mut link, false, Ok(()), now);
        for (phase, card) in [
            (Phase::Working, ready()),
            (Phase::Auth, ProviderState { auth_pending: true, ..ready() }),
            (Phase::Limits, ProviderState { budget_confirmed: false, ..ready() }),
            (Phase::ExtraUsage, ProviderState { budget_confirmed: false, extra_usage: ExtraUsage::On, ..ready() }),
            (Phase::Model, ProviderState { selected_model: None, ..ready() }),
            (Phase::Model, ProviderState { selected_model: Some("removed".into()), ..ready() }),
        ] { assert_eq!(link.phase(Claude, &card), phase); }
        assert_eq!(link.phase(Antigravity, &ProviderState { budget_confirmed: false, ..ready() }), Phase::Working);
        for (failure, phase) in [(Failure::missing("Не найден"), Phase::Missing), (Failure::refused("Запрещено"), Phase::Unsuitable)] {
            check(&mut link, false, Err(failure), now);
            assert_eq!((link.phase(Claude, &ready()), link.due()), (phase, None), "повторов нет");
        }
        let by_hand = link.check_started(true);
        assert_eq!(link.phase(Claude, &ready()), Phase::Checking);
        link.check_done(&by_hand, Ok(()), now);
    }
    #[test]
    fn a_cancelled_or_older_check_changes_nothing() {
        let (now, mut link) = (Instant::now(), Link::default());
        let first = link.check_started(false);
        link.cancel_check();
        assert!(first.cancel.load(Ordering::Acquire));
        let second = link.check_started(true);
        assert!(!link.check_done(&first, Err(&Failure::cancelled()), now));
        assert_eq!((link.phase(Claude, &ready()), link.checks()), (Phase::Checking, 0));
        assert!(link.check_done(&second, Ok(()), now), "первый результат");
        assert!(!check(&mut link, false, Ok(()), now), "второй удачный подряд в журнал не идёт");
        let third = link.check_started(false);
        link.check_done(&third, Err(&Failure::cancelled()), now);
        assert_eq!((link.phase(Claude, &ready()), link.due()), (Phase::Working, Some(now)));
        let older = link.check_started(false);
        link.check_started(true);
        assert!(older.cancel.load(Ordering::Acquire), "новая проверка останавливает прежнюю");
    }
    #[test]
    fn a_new_program_or_another_account_forgets_the_pauses() {
        let (now, mut link) = (Instant::now(), Link::default());
        for _ in 0..4 { check(&mut link, false, Err(silent()), now); }
        link.start_over(Some(now));
        assert_eq!((link.phase(Claude, &ready()), link.due(), link.reason()), (Phase::Checking, Some(now), None));
        check(&mut link, false, Err(silent()), now);
        assert_eq!(link.due(), Some(now + Duration::from_secs(5)));
        check(&mut link, false, Ok(()), now);
        link.request_done(Err(&Failure::account_changed()), now);
        assert_eq!((link.phase(Claude, &ready()), link.due()), (Phase::Checking, Some(now)));
    }
    #[test]
    fn a_check_of_the_old_program_is_not_taken_for_one_of_the_new() {
        let (now, mut link) = (Instant::now(), Link::default());
        let old = link.check_started(false);
        link.start_over(Some(now));
        assert!(old.cancel.load(Ordering::Acquire));
        let new = link.check_started(false);
        assert!(!link.check_done(&old, Ok(()), now));
        assert!(link.check_done(&new, Ok(()), now));
        let ended = link.checks();
        link.start_over(None);
        assert_eq!(link.checks(), ended, "ответ, который ждёт проверку, считает их");
    }
    #[test]
    fn an_opened_window_checks_what_does_not_work_and_old_lists() {
        let (now, mut link) = (Instant::now(), Link::default());
        check(&mut link, false, Ok(()), now);
        link.window_opened(Claude, &ready(), now + Duration::from_secs(3599));
        assert_eq!(link.due(), None);
        let later = now + Duration::from_secs(3601);
        link.window_opened(Claude, &ProviderState { auth_pending: true, ..ready() }, later);
        assert_eq!(link.due(), None, "открыта страница входа");
        link.window_opened(Claude, &ready(), later);
        assert_eq!(link.due(), Some(later));
        link.check_started(false);
        link.window_opened(Claude, &ready(), later);
        assert_eq!(link.due(), None, "проверка уже идёт");
        let mut absent = Link::default();
        absent.window_opened(Chatgpt, &ProviderState::default(), now);
        assert_eq!(absent.due(), None);
    }
    #[test]
    fn a_login_near_its_end_is_renewed_by_a_check_at_most_once_a_minute() {
        let (now, mut link) = (Instant::now(), Link::default());
        check(&mut link, false, Ok(()), now);
        link.login_ends(now);
        assert_eq!(link.due(), Some(now));
        check(&mut link, false, Ok(()), now);
        link.login_ends(now + Duration::from_secs(59));
        assert_eq!(link.due(), None, "продлить не вышло, а вход ещё живёт: не по кругу");
        link.login_ends(now + Duration::from_secs(60));
        assert_eq!(link.due(), Some(now + Duration::from_secs(60)));
        // A silent service has pauses of its own.
        let later = now + Duration::from_secs(200);
        check(&mut link, false, Err(silent()), later);
        link.login_ends(later);
        assert_eq!(link.due(), Some(later + Duration::from_secs(5)));
    }
    #[test]
    fn a_button_pressed_during_a_check_asks_for_no_other_one() {
        let (now, mut link) = (Instant::now(), Link::default());
        check(&mut link, false, Err(silent()), now);
        let going = link.check_started(false);
        link.tried_by_hand(now);
        link.check_done(&going, Ok(()), now);
        assert_eq!((link.phase(Claude, &ready()), link.due()), (Phase::Working, None));
    }
    #[test]
    fn a_service_by_a_key_waits_for_a_key_that_it_takes() {
        let (ours, now, mut link) = (Api(3), Instant::now(), Link::default());
        // The key cannot be read: there is nothing to check with.
        let lost = ProviderState { connected: false, ..ready() };
        assert_eq!(link.phase(ours, &lost), Phase::SignedOut);
        link.window_opened(ours, &lost, now);
        assert_eq!((link.due(), link.phase(ours, &ready())), (None, Phase::Checking));
        check(&mut link, false, Ok(()), now);
        assert_eq!(link.phase(ours, &ready()), Phase::Working);
        // Refused by a question, it stays refused: the list of models shows itself to anybody.
        let refusal = Failure { said: Some("Invalid API key".into()), ..Failure::signed_out("Сервис не принял ключ") };
        link.request_done(Err(&refusal), now);
        check(&mut link, false, Ok(()), now);
        assert_eq!(link.phase(ours, &ready()), Phase::SignedOut);
        assert_eq!(link.reason().as_deref(), Some("Сервис не принял ключ. Ответ сервиса: Invalid API key"));
        let text = Some("Перевод ждёт: DeepSeek не принимает ключ".into());
        assert_eq!(link.wait("DeepSeek", ours, Phase::SignedOut, false), Some(Wait { text, keep_queue: false }));
        // Only the person has the key tried again, and that is one more question.
        assert!(link.check_started(true).by_hand && !link.check_started(false).by_hand);
    }
    #[test]
    fn nothing_is_left_of_a_service_that_is_gone() {
        let (now, mut links) = (Instant::now(), Links::default());
        let going = links.of(Api(3)).check_started(false);
        links.of(Api(4)).check_now(now);
        links.forget(Api(3));
        assert!(going.cancel.load(Ordering::Acquire), "её проверка остановлена");
        assert!(!links.of(Api(3)).check_done(&going, Ok(()), now));
        assert_eq!((links.of(Api(3)).checks(), links.of(Api(3)).due(), links.of(Api(4)).due()), (0, None, Some(now)));
    }
    #[test]
    fn translation_keeps_its_queue_for_two_pauses() {
        let (now, mut link) = (Instant::now(), Link::default());
        for keep_queue in [true, true, false] {
            check(&mut link, false, Err(silent()), now);
            assert_eq!(link.wait("Claude Code", Claude, Phase::Unavailable, false), Some(Wait { text: Some("Перевод ждёт: Claude Code не отвечает".into()), keep_queue }));
        }
        let text = |phase, own_model| link.wait("ChatGPT", Chatgpt, phase, own_model).map(|wait| (wait.text, wait.keep_queue));
        assert_eq!(text(Phase::Checking, false), Some((None, true)));
        assert_eq!(text(Phase::Auth, false), Some((Some("Перевод ждёт: открыта страница входа".into()), true)));
        assert_eq!(text(Phase::SignedOut, false), Some((Some("Перевод ждёт: нужен вход в ChatGPT".into()), false)));
        assert_eq!(text(Phase::Missing, false), Some((Some("Перевод ждёт: ChatGPT не найден".into()), false)));
        assert_eq!(text(Phase::Model, false), Some((Some("Перевод ждёт: выбери модель".into()), false)));
        assert_eq!(text(Phase::Model, true), None, "у перевода своя модель");
        assert_eq!(text(Phase::Limits, false), Some((Some("Перевод ждёт: осталось проверить лимит".into()), false)));
        assert_eq!(link.wait("Claude Code", Claude, Phase::Limits, true).unwrap().text.as_deref(), Some("Перевод ждёт: осталось проверить доплату"));
        for phase in [Phase::Working, Phase::ExtraUsage] { assert_eq!(text(phase, false), None); }
        link.start_over(None);
        check(&mut link, false, Err(Failure::unsuitable("Нужна личная подписка")), now);
        assert_eq!(link.wait("Claude Code", Claude, Phase::Unsuitable, false).unwrap().text.as_deref(), Some("Перевод ждёт. Нужна личная подписка"));
    }
}
