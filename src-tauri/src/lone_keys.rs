//! A short press of Ctrl or Alt on its own asks for an answer. `Tap` holds the rules, `Watcher` hears the keys of Windows.
//! The windows of the app follow the same rules in `src/lone-key.ts`.

/// Longer than this the key was held, not pressed.
pub const LIMIT_MS: u32 = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoneKey { Ctrl, Alt }

impl LoneKey {
    /// Alt asks for a detailed answer, Ctrl for a fast one.
    pub fn detailed(self) -> bool { self == Self::Alt }
}

/// The keys that count, by their virtual key codes in Windows: left Ctrl, right Ctrl, left Alt, right Alt.
const CODES: [u32; 4] = [0xA2, 0xA3, 0xA4, 0xA5];

/// Tells a short press of one key from everything else. Times are in milliseconds of a clock that starts again from zero.
#[derive(Default)]
pub struct Tap {
    /// Which of `CODES` are down. A key that repeats while it is held is not pressed anew.
    pressed: [bool; 4],
    /// The key whose press may still be a short one, and when it went down.
    candidate: Option<(usize, u32)>,
}

impl Tap {
    /// `alone`: nothing else is pressed, neither a key nor a button of the mouse. True: a press has begun, and from now on
    /// the mouse matters.
    pub fn down(&mut self, code: u32, at: u32, alone: impl FnOnce() -> bool) -> bool {
        let key = CODES.iter().position(|known| *known == code);
        if key.is_some_and(|key| std::mem::replace(&mut self.pressed[key], true)) { return false; }
        self.candidate = key.filter(|_| alone()).map(|key| (key, at));
        self.candidate.is_some()
    }
    pub fn up(&mut self, code: u32, at: u32) -> Option<LoneKey> {
        let key = CODES.iter().position(|known| *known == code);
        if let Some(key) = key { self.pressed[key] = false; }
        let (candidate, since) = self.candidate.take()?;
        (key == Some(candidate) && at.wrapping_sub(since) <= LIMIT_MS)
            .then_some(if candidate < 2 { LoneKey::Ctrl } else { LoneKey::Alt })
    }
    /// Something else happened: a click, the wheel, a key pressed by a program.
    pub fn other(&mut self) { self.candidate = None; }
    /// The press may still turn out to be a short one.
    pub fn waits(&self, at: u32) -> bool { self.candidate.is_some_and(|(_, since)| at.wrapping_sub(since) <= LIMIT_MS) }
}

/// Keeps a watcher only while it is wanted.
#[derive(Default)]
pub enum Switch<W> {
    #[default]
    Off,
    On(W),
    /// Windows refused. It is asked again only after the keys have not been wanted: `follow` runs many times a second.
    Refused,
}

/// What has just changed, for the journal and the window.
#[derive(Debug, PartialEq, Eq)]
pub enum Change { On, Off, Refused(String) }

impl<W> Switch<W> {
    pub fn follow(&mut self, wanted: bool, start: impl FnOnce() -> Result<W, String>) -> Option<Change> {
        let (next, change) = match (wanted, &*self) {
            (true, Self::Off) => match start() {
                Ok(watcher) => (Self::On(watcher), Some(Change::On)),
                Err(reason) => (Self::Refused, Some(Change::Refused(reason))),
            },
            (false, Self::On(_)) => (Self::Off, Some(Change::Off)),
            (false, Self::Refused) => (Self::Off, None),
            _ => return None,
        };
        *self = next;
        change
    }
}

#[cfg(windows)]
pub use watcher::Watcher;

#[cfg(windows)]
mod watcher {
    use super::{LoneKey, Tap};
    use std::{cell::{Cell, RefCell}, sync::mpsc, thread::JoinHandle};
    use windows::Win32::{
        Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            Threading::{GetCurrentProcessId, GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL},
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY,
                VK_CONTROL, VK_MENU,
            },
            WindowsAndMessaging::{
                CallNextHookEx, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, PeekMessageW, PostThreadMessageW,
                SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLKHF_UP, MSG, MSLLHOOKSTRUCT,
                PM_NOREMOVE, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_MOUSEMOVE, WM_QUIT, WM_USER,
            },
        },
    };

    /// Marks the empty key this module sends, so that it does not hear itself.
    const OURS: usize = 0x5757_5445;
    /// A key no keyboard has and no program knows. AutoHotkey hides Alt with the same one.
    const EMPTY_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
    /// Messages of the thread to itself: a key was pressed on its own; it is time to look whether the mouse matters.
    const TAPPED: u32 = WM_APP;
    const MOUSE: u32 = WM_APP + 1;

    thread_local! {
        static TAP: RefCell<Tap> = RefCell::default();
        static MOUSE_HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
    }

    /// Hears the keys of all programs for as long as it lives. It looks only at Ctrl, Alt and at the fact that something else
    /// happened, and keeps nothing.
    pub struct Watcher { thread: u32, worker: Option<JoinHandle<()>> }

    impl Watcher {
        /// `tapped` is called in the thread every key waits for, so it only passes the word on.
        pub fn start(tapped: impl Fn(LoneKey) + Send + 'static) -> Result<Self, String> {
            let (ready, started) = mpsc::channel();
            let worker = std::thread::Builder::new().name("lone-keys".into()).spawn(move || listen(&ready, &tapped))
                .map_err(|error| error.to_string())?;
            let thread = started.recv().map_err(|_| "поток клавиш закрылся".to_string())??;
            Ok(Self { thread, worker: Some(worker) })
        }
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
            if let Some(worker) = self.worker.take() { let _ = worker.join(); }
        }
    }

    fn listen(ready: &mpsc::Sender<Result<u32, String>>, tapped: &impl Fn(LoneKey)) {
        let mut message = MSG::default();
        unsafe {
            // Windows holds every key until this thread has seen it, and recognition may take the whole processor.
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
            // The queue has to be there before anyone posts to it.
            let _ = PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE);
            let module = GetModuleHandleW(None).ok().map(HINSTANCE::from);
            let keys = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), module, 0) {
                Ok(hook) => hook,
                Err(error) => { let _ = ready.send(Err(error.message())); return; }
            };
            let _ = ready.send(Ok(GetCurrentThreadId()));
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                match message.message {
                    TAPPED => tapped(if message.wParam.0 == 0 { LoneKey::Ctrl } else { LoneKey::Alt }),
                    MOUSE => follow_the_mouse(message.time, module),
                    _ => {}
                }
            }
            if let Some(hook) = MOUSE_HOOK.take() { let _ = UnhookWindowsHookEx(hook); }
            let _ = UnhookWindowsHookEx(keys);
        }
    }

    /// The mouse is heard only while a press may still be a short one: otherwise each of its moves would wait for this thread.
    fn follow_the_mouse(now: u32, module: Option<HINSTANCE>) {
        let matters = TAP.with_borrow(|tap| tap.waits(now));
        match MOUSE_HOOK.get() {
            None if matters => MOUSE_HOOK.set(unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), module, 0) }.ok()),
            Some(hook) if !matters => { let _ = unsafe { UnhookWindowsHookEx(hook) }; MOUSE_HOOK.set(None); }
            _ => {}
        }
    }

    fn post(message: u32, value: usize) {
        let _ = unsafe { PostThreadMessageW(GetCurrentThreadId(), message, WPARAM(value), LPARAM(0)) };
    }

    unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            let event = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
            if event.dwExtraInfo != OURS { heard(event); }
        }
        unsafe { CallNextHookEx(None, code, message, data) }
    }

    fn heard(event: &KBDLLHOOKSTRUCT) {
        let (key, waits) = TAP.with_borrow_mut(|tap| {
            let key = if event.flags.contains(LLKHF_INJECTED) {
                // A program pressed it. Tauri does so with Alt itself, to bring a window to the front.
                tap.other();
                None
            } else if event.flags.contains(LLKHF_UP) {
                tap.up(event.vkCode, event.time)
            } else {
                tap.down(event.vkCode, event.time, || nothing_else_is_pressed(event.vkCode));
                None
            };
            (key, tap.waits(event.time))
        });
        if waits != MOUSE_HOOK.get().is_some() { post(MOUSE, 0); }
        // The windows of the app hear their keys themselves: only the page knows what is open in it.
        if let Some(key) = key.filter(|_| !app_in_front()) {
            if key == LoneKey::Alt { hide_alt(); }
            post(TAPPED, key.detailed().into());
        }
    }

    unsafe extern "system" fn on_mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            let at = unsafe { &*(data.0 as *const MSLLHOOKSTRUCT) }.time;
            let waits = TAP.with_borrow_mut(|tap| {
                if message.0 as u32 != WM_MOUSEMOVE { tap.other(); }
                tap.waits(at)
            });
            if !waits { post(MOUSE, 0); }
        }
        unsafe { CallNextHookEx(None, code, message, data) }
    }

    fn nothing_else_is_pressed(code: u32) -> bool {
        // Beside the left and the right key Windows has a state for either of them.
        let either = if code < 0xA4 { VK_CONTROL } else { VK_MENU };
        (1..=0xFE).filter(|other| *other != code && *other != u32::from(either.0))
            .all(|other| unsafe { GetAsyncKeyState(other as i32) } >= 0)
    }

    fn app_in_front() -> bool {
        let mut process = 0;
        unsafe {
            GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process));
            process == GetCurrentProcessId()
        }
    }

    /// Alt released on its own opens the menu of the program in front. After another key it does not.
    fn hide_alt() {
        let empty = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: EMPTY_KEY, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: OURS } },
        };
        unsafe { SendInput(&[empty(KEYBD_EVENT_FLAGS(0)), empty(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32) };
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        #[ignore = "Hears the keys of the whole computer for a moment"]
        fn the_watcher_starts_and_leaves_at_once() {
            for _ in 0..3 {
                let began = std::time::Instant::now();
                drop(Watcher::start(|_| {}).unwrap());
                assert!(began.elapsed() < std::time::Duration::from_secs(1));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LEFT_CTRL: u32 = 0xA2;
    const RIGHT_CTRL: u32 = 0xA3;
    const LEFT_ALT: u32 = 0xA4;
    const RIGHT_ALT: u32 = 0xA5;
    const LEFT_SHIFT: u32 = 0xA0;
    const C: u32 = 0x43;

    /// What a list of events ends with. A key is alone when the list has nothing else pressed at that moment.
    fn play(events: &[(u32, bool, u32)]) -> Vec<LoneKey> {
        let mut tap = Tap::default();
        let mut pressed: Vec<u32> = Vec::new();
        let mut heard = Vec::new();
        for (code, down, at) in events {
            if *down {
                tap.down(*code, *at, || pressed.iter().all(|other| other == code));
                if !pressed.contains(code) { pressed.push(*code); }
            } else {
                pressed.retain(|other| other != code);
                heard.extend(tap.up(*code, *at));
            }
        }
        heard
    }
    const DOWN: bool = true;
    const UP: bool = false;

    #[test]
    fn a_short_press_of_either_ctrl_or_alt_counts() {
        for (code, key) in [(LEFT_CTRL, LoneKey::Ctrl), (RIGHT_CTRL, LoneKey::Ctrl), (LEFT_ALT, LoneKey::Alt), (RIGHT_ALT, LoneKey::Alt)] {
            assert_eq!(play(&[(code, DOWN, 1000), (code, UP, 1080)]), [key], "{code:#x}");
        }
        assert!(LoneKey::Alt.detailed() && !LoneKey::Ctrl.detailed());
    }
    #[test]
    fn other_keys_on_their_own_mean_nothing() {
        for code in [LEFT_SHIFT, C, 0x5B, 0x1B] { assert_eq!(play(&[(code, DOWN, 1000), (code, UP, 1080)]), [], "{code:#x}"); }
    }
    #[test]
    fn half_a_second_is_the_limit() {
        assert_eq!(play(&[(LEFT_CTRL, DOWN, 1000), (LEFT_CTRL, UP, 1500)]), [LoneKey::Ctrl]);
        assert_eq!(play(&[(LEFT_CTRL, DOWN, 1000), (LEFT_CTRL, UP, 1501)]), []);
    }
    #[test]
    fn a_held_key_that_repeats_does_not_begin_a_new_press() {
        assert_eq!(play(&[(LEFT_ALT, DOWN, 1000), (LEFT_ALT, DOWN, 1500), (LEFT_ALT, DOWN, 1530), (LEFT_ALT, UP, 1560)]), []);
    }
    #[test]
    fn a_combination_is_not_a_press_on_its_own() {
        assert_eq!(play(&[(LEFT_CTRL, DOWN, 1000), (C, DOWN, 1050), (C, UP, 1090), (LEFT_CTRL, UP, 1120)]), []);
        // The letter was released after the key.
        assert_eq!(play(&[(LEFT_CTRL, DOWN, 1000), (C, DOWN, 1050), (LEFT_CTRL, UP, 1090), (C, UP, 1120)]), []);
        // The language changes with Alt+Shift, whichever key goes first.
        assert_eq!(play(&[(LEFT_ALT, DOWN, 1000), (LEFT_SHIFT, DOWN, 1040), (LEFT_SHIFT, UP, 1080), (LEFT_ALT, UP, 1100)]), []);
        assert_eq!(play(&[(LEFT_SHIFT, DOWN, 1000), (LEFT_ALT, DOWN, 1040), (LEFT_ALT, UP, 1080), (LEFT_SHIFT, UP, 1100)]), []);
        assert_eq!(play(&[(LEFT_CTRL, DOWN, 1000), (RIGHT_CTRL, DOWN, 1040), (RIGHT_CTRL, UP, 1080), (LEFT_CTRL, UP, 1100)]), []);
    }
    #[test]
    fn a_key_that_was_part_of_a_combination_does_not_count_until_it_is_released() {
        // Ctrl+Alt held until Alt repeats, then Ctrl is released first.
        assert_eq!(play(&[(LEFT_CTRL, DOWN, 1000), (LEFT_ALT, DOWN, 1050), (LEFT_CTRL, UP, 1700), (LEFT_ALT, DOWN, 1710), (LEFT_ALT, UP, 1760)]), []);
        assert_eq!(play(&[(LEFT_SHIFT, DOWN, 1000), (LEFT_CTRL, DOWN, 1050), (LEFT_SHIFT, UP, 1700), (LEFT_CTRL, DOWN, 1710), (LEFT_CTRL, UP, 1760)]), []);
        // The next press is a new one.
        assert_eq!(play(&[(LEFT_CTRL, DOWN, 1000), (C, DOWN, 1050), (C, UP, 1090), (LEFT_CTRL, UP, 1120),
            (LEFT_CTRL, DOWN, 1300), (LEFT_CTRL, UP, 1380)]), [LoneKey::Ctrl]);
    }
    #[test]
    fn the_right_alt_of_a_layout_with_alt_gr_comes_with_a_ctrl_and_means_nothing() {
        assert_eq!(play(&[(LEFT_CTRL, DOWN, 1000), (RIGHT_ALT, DOWN, 1000), (LEFT_CTRL, UP, 1080), (RIGHT_ALT, UP, 1080)]), []);
    }
    #[test]
    fn a_click_or_the_wheel_during_the_press_cancels_it() {
        let mut tap = Tap::default();
        assert!(tap.down(LEFT_CTRL, 1000, || true));
        tap.other();
        // The key goes on repeating after the click.
        assert!(!tap.down(LEFT_CTRL, 1100, || true));
        assert_eq!(tap.up(LEFT_CTRL, 1200), None);
        assert!(tap.down(LEFT_CTRL, 1300, || true));
        assert_eq!(tap.up(LEFT_CTRL, 1380), Some(LoneKey::Ctrl));
    }
    #[test]
    fn the_mouse_matters_only_while_the_press_may_still_be_short() {
        let mut tap = Tap::default();
        assert!(!tap.waits(1000));
        tap.down(LEFT_CTRL, 1000, || true);
        assert!(tap.waits(1000) && tap.waits(1500) && !tap.waits(1501));
        tap.other();
        assert!(!tap.waits(1100));
        tap.up(LEFT_CTRL, 1200);
        tap.down(LEFT_ALT, 1300, || false);
        assert!(!tap.waits(1310), "a key pressed beside another one");
    }
    #[test]
    fn a_release_that_nobody_heard_costs_one_press() {
        let mut tap = Tap::default();
        // The screen was locked while Ctrl was held.
        tap.down(LEFT_CTRL, 1000, || true);
        // The other key is not in the way of the lost one.
        assert!(tap.down(LEFT_ALT, 9000, || true));
        assert_eq!(tap.up(LEFT_ALT, 9080), Some(LoneKey::Alt));
        assert!(!tap.down(LEFT_CTRL, 9500, || true));
        assert_eq!(tap.up(LEFT_CTRL, 9580), None);
        tap.down(LEFT_CTRL, 9900, || true);
        assert_eq!(tap.up(LEFT_CTRL, 9980), Some(LoneKey::Ctrl));
    }
    #[test]
    fn the_clock_of_windows_starts_again_from_zero() {
        assert_eq!(play(&[(LEFT_CTRL, DOWN, u32::MAX - 20), (LEFT_CTRL, UP, 40)]), [LoneKey::Ctrl]);
        assert_eq!(play(&[(LEFT_CTRL, DOWN, u32::MAX - 20), (LEFT_CTRL, UP, 900)]), []);
    }
    #[test]
    fn the_watcher_lives_only_while_it_is_wanted() {
        let mut switch = Switch::default();
        assert_eq!(switch.follow(false, || -> Result<&str, String> { panic!("nobody wants it") }), None);
        assert_eq!(switch.follow(true, || Ok("watcher")), Some(Change::On));
        assert!(matches!(switch, Switch::On("watcher")));
        assert_eq!(switch.follow(true, || panic!("one is enough")), None);
        assert_eq!(switch.follow(false, || panic!("nobody wants it")), Some(Change::Off));
        assert!(matches!(switch, Switch::Off));
    }
    #[test]
    fn a_refusal_is_told_once_and_the_next_talk_tries_again() {
        let mut switch: Switch<&str> = Switch::default();
        assert_eq!(switch.follow(true, || Err("no".into())), Some(Change::Refused("no".into())));
        assert_eq!(switch.follow(true, || panic!("it was refused a moment ago")), None);
        assert_eq!(switch.follow(false, || panic!("nobody wants it")), None);
        assert_eq!(switch.follow(true, || Ok("watcher")), Some(Change::On));
    }
}
