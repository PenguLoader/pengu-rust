//! What a key does: the main page's hotkeys, as the docs give them, and the
//! zoom keys of a DevTools window. Decided apart from CEF, so it is tested.
//!
//! - F12, or Ctrl+Shift+I: DevTools
//! - Ctrl+Shift+R: reload the page, without the cache
//! - Ctrl+Shift+Enter: restart the client, once the user confirms
//!
//! A key acts when it goes down. Its release, and the character it types,
//! go on to the page.

use pengu_cef_sys::{
    EVENTFLAG_CONTROL_DOWN, EVENTFLAG_SHIFT_DOWN, KEYEVENT_KEYDOWN, KEYEVENT_RAWKEYDOWN,
    cef_key_event_t,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_F12, VK_OEM_MINUS, VK_OEM_PLUS, VK_RETURN,
};

const F12: i32 = VK_F12 as i32;
const RETURN: i32 = VK_RETURN as i32;
const OEM_PLUS: i32 = VK_OEM_PLUS as i32;
const OEM_MINUS: i32 = VK_OEM_MINUS as i32;

/// The parts of a key event that decide what it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Key {
    /// Whether the key went down, rather than up or typing a character.
    pub(super) down: bool,
    pub(super) ctrl: bool,
    pub(super) shift: bool,
    /// The Windows virtual-key code.
    pub(super) code: i32,
    /// Whether the focus is on a field that takes text, where every key is
    /// the page's.
    pub(super) editable: bool,
}

impl Key {
    pub(super) fn from_event(event: &cef_key_event_t) -> Self {
        let held = |flag: i32| event.modifiers & flag.cast_unsigned() != 0;
        Self {
            down: event.type_ == KEYEVENT_RAWKEYDOWN || event.type_ == KEYEVENT_KEYDOWN,
            ctrl: held(EVENTFLAG_CONTROL_DOWN.0),
            shift: held(EVENTFLAG_SHIFT_DOWN.0),
            code: event.windows_key_code,
            editable: event.focus_on_editable_field != 0,
        }
    }
}

/// What a hotkey on the main page does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    DevTools,
    Reload,
    Restart,
}

/// The hotkey `key` is, if any.
pub(super) fn action(key: Key) -> Option<Action> {
    if key.editable || !key.down {
        return None;
    }
    let ctrl_shift = key.ctrl && key.shift;
    match key.code {
        F12 => Some(Action::DevTools),
        code if ctrl_shift && code == i32::from(b'I') => Some(Action::DevTools),
        code if ctrl_shift && code == i32::from(b'R') => Some(Action::Reload),
        RETURN if ctrl_shift => Some(Action::Restart),
        _ => None,
    }
}

/// A zoom step in a DevTools window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Zoom {
    In,
    Out,
    /// Back to the window's own scale.
    Reset,
}

/// The zoom step `key` is in a DevTools window, if any: Ctrl with `+`, `-`
/// or `0`, wherever the focus is.
pub(super) fn zoom(key: Key) -> Option<Zoom> {
    if !key.down || !key.ctrl {
        return None;
    }
    match key.code {
        OEM_PLUS => Some(Zoom::In),
        OEM_MINUS => Some(Zoom::Out),
        code if code == i32::from(b'0') => Some(Zoom::Reset),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pengu_cef_sys::{EVENTFLAG_ALT_DOWN, KEYEVENT_CHAR, KEYEVENT_KEYUP};

    fn key(code: i32, ctrl: bool, shift: bool) -> Key {
        Key {
            down: true,
            ctrl,
            shift,
            code,
            editable: false,
        }
    }

    fn letter(letter: u8) -> i32 {
        i32::from(letter)
    }

    #[test]
    fn the_documented_hotkeys_act() {
        assert_eq!(action(key(F12, false, false)), Some(Action::DevTools));
        assert_eq!(
            action(key(letter(b'I'), true, true)),
            Some(Action::DevTools)
        );
        assert_eq!(action(key(letter(b'R'), true, true)), Some(Action::Reload));
        assert_eq!(action(key(RETURN, true, true)), Some(Action::Restart));
    }

    #[test]
    fn ctrl_or_shift_alone_is_not_a_hotkey() {
        for (ctrl, shift) in [(true, false), (false, true), (false, false)] {
            for code in [letter(b'I'), letter(b'R'), RETURN] {
                assert_eq!(
                    action(key(code, ctrl, shift)),
                    None,
                    "{code} {ctrl} {shift}"
                );
            }
        }
    }

    #[test]
    fn a_hotkey_acts_once_and_not_in_a_text_field() {
        let released = Key {
            down: false,
            ..key(letter(b'R'), true, true)
        };
        assert_eq!(action(released), None);
        let typing = Key {
            editable: true,
            ..key(F12, false, false)
        };
        assert_eq!(action(typing), None);
        assert_eq!(action(key(letter(b'X'), true, true)), None);
    }

    #[test]
    fn ctrl_with_plus_minus_and_zero_zooms_devtools() {
        assert_eq!(zoom(key(OEM_PLUS, true, false)), Some(Zoom::In));
        assert_eq!(zoom(key(OEM_MINUS, true, true)), Some(Zoom::Out));
        assert_eq!(zoom(key(letter(b'0'), true, false)), Some(Zoom::Reset));
        assert_eq!(zoom(key(OEM_PLUS, false, false)), None);
        let released = Key {
            down: false,
            ..key(OEM_PLUS, true, false)
        };
        assert_eq!(zoom(released), None);
    }

    #[test]
    fn an_event_reads_as_its_key() {
        let event = |type_, modifiers: i32, focus_on_editable_field| cef_key_event_t {
            type_,
            modifiers: modifiers.cast_unsigned(),
            windows_key_code: letter(b'R'),
            native_key_code: 0,
            is_system_key: 0,
            character: 0,
            unmodified_character: 0,
            focus_on_editable_field,
        };
        let ctrl_shift = EVENTFLAG_CONTROL_DOWN.0 | EVENTFLAG_SHIFT_DOWN.0;
        assert_eq!(
            Key::from_event(&event(KEYEVENT_RAWKEYDOWN, ctrl_shift, 0)),
            key(letter(b'R'), true, true)
        );
        assert!(!Key::from_event(&event(KEYEVENT_KEYUP, ctrl_shift, 0)).down);
        assert!(!Key::from_event(&event(KEYEVENT_CHAR, ctrl_shift, 0)).down);
        assert!(Key::from_event(&event(KEYEVENT_RAWKEYDOWN, ctrl_shift, 1)).editable);
        let alt = Key::from_event(&event(KEYEVENT_RAWKEYDOWN, EVENTFLAG_ALT_DOWN.0, 0));
        assert!(!alt.ctrl && !alt.shift);
    }
}
