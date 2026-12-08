use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut, ShortcutState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyAction { Menu, NewRoom, Screenshot }

pub fn bindings() -> [(Shortcut, HotkeyAction, &'static str); 3] {
    let modifiers = Some(Modifiers::CONTROL | Modifiers::ALT);
    [
        (Shortcut::new(modifiers, Code::KeyM), HotkeyAction::Menu, "Ctrl+Alt+M"),
        (Shortcut::new(modifiers, Code::KeyN), HotkeyAction::NewRoom, "Ctrl+Alt+N"),
        (Shortcut::new(modifiers, Code::KeyS), HotkeyAction::Screenshot, "Ctrl+Alt+S"),
    ]
}

pub fn action(shortcut: &Shortcut, state: ShortcutState) -> Option<HotkeyAction> {
    if state != ShortcutState::Pressed { return None; }
    bindings().iter().find(|(key, _, _)| key == shortcut).map(|(_, action, _)| *action)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_only_dispatch_their_own_pressed_combination() {
        for (shortcut, expected, _) in bindings() {
            assert_eq!(action(&shortcut, ShortcutState::Pressed), Some(expected));
            assert_eq!(action(&shortcut, ShortcutState::Released), None);
        }
        for modifiers in [None, Some(Modifiers::CONTROL), Some(Modifiers::ALT), Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT)] {
            assert_eq!(action(&Shortcut::new(modifiers, Code::KeyN), ShortcutState::Pressed), None);
        }
        let ids: std::collections::HashSet<_> = bindings().iter().map(|(shortcut, _, _)| shortcut.id()).collect();
        assert_eq!(ids.len(), bindings().len());
    }
    #[test]
    fn ctrl_alt_s_takes_a_screenshot() {
        let shortcut = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyS);
        assert_eq!(action(&shortcut, ShortcutState::Pressed), Some(HotkeyAction::Screenshot));
        assert!(bindings().iter().any(|(_, action, label)| *action == HotkeyAction::Screenshot && *label == "Ctrl+Alt+S"));
    }
}
