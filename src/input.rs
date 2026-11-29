use winit::event::{KeyEvent, MouseButton};
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::terminal::TerminalModes;
use crate::workspace::{FocusDir, SplitDirection};

/// Terminal-local shortcut or bytes to transmit to the PTY.
#[derive(Debug, PartialEq, Eq)]
pub enum InputAction {
    None,
    SendBytes(Vec<u8>),
    Copy,
    Paste,
    ScrollUp(isize),
    ScrollDown(isize),
    ZoomIn,
    ZoomOut,
    ZoomReset,
    NewTab,
    ClosePane,
    NextTab,
    PrevTab,
    SelectTab(usize),
    SplitPane(SplitDirection),
    FocusPane(FocusDir),
    ResizePane(FocusDir),
    EqualizeSplits,
    TogglePaneZoom,
    JumpPrevPrompt,
    JumpNextPrompt,
    ToggleSearch,
    CopyLastCommand,
    OpenPreferences,
}

/// Translates a winit keyboard press + active modifiers into either a local shortcut
/// or the VT/ANSI byte sequence expected by Linux shells and terminal applications.
pub fn translate_key(event: &KeyEvent, mods: ModifiersState, modes: TerminalModes) -> InputAction {
    translate_key_parts(
        &event.logical_key,
        event.text.as_deref(),
        mods,
        modes,
    )
}

pub(crate) fn translate_key_parts(
    logical_key: &Key,
    event_text: Option<&str>,
    mods: ModifiersState,
    modes: TerminalModes,
) -> InputAction {
    let ctrl = mods.control_key();
    let alt = mods.alt_key();
    let shift = mods.shift_key();

    // Ctrl+Shift shortcuts (clipboard, tabs, splits, zoom, search, pane focus, prompt nav)
    if ctrl && shift && !alt {
        match logical_key {
            Key::Character(s) => match s.to_ascii_lowercase().as_str() {
                "c" => return InputAction::Copy,
                "v" => return InputAction::Paste,
                "t" => return InputAction::NewTab,
                "w" => return InputAction::ClosePane,
                "d" => return InputAction::SplitPane(SplitDirection::Horizontal),
                "e" => return InputAction::SplitPane(SplitDirection::Vertical),
                "z" => return InputAction::TogglePaneZoom,
                "f" => return InputAction::ToggleSearch,
                "g" => return InputAction::CopyLastCommand,
                _ => {}
            },
            Key::Named(NamedKey::Tab) => return InputAction::PrevTab,
            Key::Named(NamedKey::ArrowLeft) => return InputAction::FocusPane(FocusDir::Left),
            Key::Named(NamedKey::ArrowRight) => return InputAction::FocusPane(FocusDir::Right),
            Key::Named(NamedKey::ArrowUp) => return InputAction::FocusPane(FocusDir::Up),
            Key::Named(NamedKey::ArrowDown) => return InputAction::FocusPane(FocusDir::Down),
            Key::Named(NamedKey::PageUp) => return InputAction::JumpPrevPrompt,
            Key::Named(NamedKey::PageDown) => return InputAction::JumpNextPrompt,
            _ => {}
        }
    }

    // Ctrl+Alt shortcuts (split resize & equalize)
    if ctrl && alt && !shift {
        match logical_key {
            Key::Named(NamedKey::ArrowLeft) => return InputAction::ResizePane(FocusDir::Left),
            Key::Named(NamedKey::ArrowRight) => return InputAction::ResizePane(FocusDir::Right),
            Key::Named(NamedKey::ArrowUp) => return InputAction::ResizePane(FocusDir::Up),
            Key::Named(NamedKey::ArrowDown) => return InputAction::ResizePane(FocusDir::Down),
            Key::Character(s) if s == "0" => return InputAction::EqualizeSplits,
            _ => {}
        }
    }

    // Ctrl+Tab -> Next tab
    if ctrl && !shift && !alt && matches!(logical_key, Key::Named(NamedKey::Tab)) {
        return InputAction::NextTab;
    }

    // Alt+1..9 -> Direct tab selection (falls back to shell if only 1 tab is open)
    if alt && !ctrl && !shift {
        if let Key::Character(ref s) = logical_key {
            if let Some(ch) = s.chars().next() {
                if ('1'..='9').contains(&ch) && s.len() == 1 {
                    return InputAction::SelectTab((ch as usize) - ('1' as usize));
                }
            }
        }
    }

    if shift && !ctrl && !alt {
        match logical_key {
            Key::Named(NamedKey::Insert) => return InputAction::Paste,
            Key::Named(NamedKey::PageUp) => return InputAction::ScrollUp(10),
            Key::Named(NamedKey::PageDown) => return InputAction::ScrollDown(10),
            _ => {}
        }
    }

    // Font zoom & Preferences (Ctrl+,) shortcuts
    if ctrl && !alt {
        if let Key::Character(ref s) = logical_key {
            match s.as_str() {
                "+" | "=" => return InputAction::ZoomIn,
                "-" => return InputAction::ZoomOut,
                "0" => return InputAction::ZoomReset,
                "," => return InputAction::OpenPreferences,
                _ => {}
            }
        }
    }

    // Xterm modifier parameter: 1 + (shift?1:0) + (alt?2:0) + (ctrl?4:0)
    let xterm_mod = 1 + (shift as u8) + ((alt as u8) * 2) + ((ctrl as u8) * 4);
    let kitty_disambiguate = (modes.kitty_keyboard_flags & 1) != 0;

    match logical_key {
        Key::Named(named) => {
            // Kitty Keyboard Protocol (CSI u) disambiguation for Enter, Esc, Tab, Backspace
            if kitty_disambiguate {
                if let Some(csi_u) = kitty_named_key(named, xterm_mod) {
                    return InputAction::SendBytes(csi_u);
                }
            }
            let bytes = match named {
                NamedKey::Enter => {
                    if shift && !ctrl && !alt {
                        // Also allow Shift+Enter CSI u when app uses modern readline/CLIs?
                        // Keep standard CR when kitty mode is off; Shift+Enter in Kitty mode handled above.
                        b"\r".to_vec()
                    } else {
                        b"\r".to_vec()
                    }
                }
                NamedKey::Backspace => {
                    if alt {
                        b"\x1b\x7f".to_vec()
                    } else if ctrl {
                        b"\x08".to_vec()
                    } else {
                        b"\x7f".to_vec()
                    }
                }
                NamedKey::Tab => {
                    if shift {
                        b"\x1b[Z".to_vec()
                    } else {
                        b"\t".to_vec()
                    }
                }
                NamedKey::Escape => b"\x1b".to_vec(),
                NamedKey::Space => {
                    if ctrl {
                        vec![0x00]
                    } else if alt {
                        b"\x1b ".to_vec()
                    } else {
                        b" ".to_vec()
                    }
                }
                NamedKey::ArrowUp => arrow_seq(b'A', xterm_mod, modes.application_cursor_keys),
                NamedKey::ArrowDown => arrow_seq(b'B', xterm_mod, modes.application_cursor_keys),
                NamedKey::ArrowRight => arrow_seq(b'C', xterm_mod, modes.application_cursor_keys),
                NamedKey::ArrowLeft => arrow_seq(b'D', xterm_mod, modes.application_cursor_keys),
                NamedKey::Home => arrow_seq(b'H', xterm_mod, modes.application_cursor_keys),
                NamedKey::End => arrow_seq(b'F', xterm_mod, modes.application_cursor_keys),
                NamedKey::Insert => tilde_seq(2, xterm_mod),
                NamedKey::Delete => tilde_seq(3, xterm_mod),
                NamedKey::PageUp => tilde_seq(5, xterm_mod),
                NamedKey::PageDown => tilde_seq(6, xterm_mod),
                NamedKey::F1 => fn_ss3_or_csi(b'P', xterm_mod),
                NamedKey::F2 => fn_ss3_or_csi(b'Q', xterm_mod),
                NamedKey::F3 => fn_ss3_or_csi(b'R', xterm_mod),
                NamedKey::F4 => fn_ss3_or_csi(b'S', xterm_mod),
                NamedKey::F5 => tilde_seq(15, xterm_mod),
                NamedKey::F6 => tilde_seq(17, xterm_mod),
                NamedKey::F7 => tilde_seq(18, xterm_mod),
                NamedKey::F8 => tilde_seq(19, xterm_mod),
                NamedKey::F9 => tilde_seq(20, xterm_mod),
                NamedKey::F10 => tilde_seq(21, xterm_mod),
                NamedKey::F11 => tilde_seq(23, xterm_mod),
                NamedKey::F12 => tilde_seq(24, xterm_mod),
                _ => return InputAction::None,
            };
            InputAction::SendBytes(bytes)
        }
        Key::Character(s) => {
            if kitty_disambiguate && (ctrl || alt) {
                if let Some(ch) = s.chars().next() {
                    if s.chars().count() == 1 && !ch.is_control() {
                        let codepoint = ch.to_ascii_lowercase() as u32;
                        return InputAction::SendBytes(
                            format!("\x1b[{};{}u", codepoint, xterm_mod).into_bytes(),
                        );
                    }
                }
            }
            if ctrl {
                if let Some(ch) = s.chars().next() {
                    if let Some(ctrl_byte) = ctrl_char_to_byte(ch) {
                        let mut out = Vec::with_capacity(2);
                        if alt {
                            out.push(0x1B);
                        }
                        out.push(ctrl_byte);
                        return InputAction::SendBytes(out);
                    }
                }
            }

            let text = event_text.filter(|t| !t.is_empty()).unwrap_or(s.as_str());

            let mut out = Vec::with_capacity(text.len() + 1);
            if alt {
                out.push(0x1B);
            }
            out.extend_from_slice(text.as_bytes());
            InputAction::SendBytes(out)
        }
        Key::Dead(_) => InputAction::None,
        _ => {
            if let Some(text) = event_text {
                if !text.is_empty() {
                    return InputAction::SendBytes(text.as_bytes().to_vec());
                }
            }
            InputAction::None
        }
    }
}

pub fn mouse_button_code(button: MouseButton) -> Option<u8> {
    match button {
        MouseButton::Left => Some(0),
        MouseButton::Middle => Some(1),
        MouseButton::Right => Some(2),
        _ => None,
    }
}

/// Encodes a mouse event in either SGR (`?1006h`) or legacy X10/Normal format.
pub fn encode_mouse_event(
    button_code: u8,
    col: usize,
    row: usize,
    pressed: bool,
    motion: bool,
    mods: ModifiersState,
    sgr: bool,
) -> Option<Vec<u8>> {
    let mut cb = button_code;
    if motion {
        cb |= 32;
    }
    if mods.shift_key() {
        cb |= 4;
    }
    if mods.alt_key() {
        cb |= 8;
    }
    if mods.control_key() {
        cb |= 16;
    }

    let col1 = col + 1;
    let row1 = row + 1;

    if sgr {
        let suffix = if pressed || motion { 'M' } else { 'm' };
        Some(format!("\x1b[<{};{};{}{}", cb, col1, row1, suffix).into_bytes())
    } else {
        if col1 > 223 || row1 > 223 {
            return None;
        }
        let legacy_cb = if !pressed && !motion {
            (cb & !0b11) | 3
        } else {
            cb
        };
        Some(vec![
            0x1B,
            b'[',
            b'M',
            32 + legacy_cb,
            32 + col1 as u8,
            32 + row1 as u8,
        ])
    }
}

fn kitty_named_key(named: &NamedKey, xterm_mod: u8) -> Option<Vec<u8>> {
    match named {
        NamedKey::Escape => {
            if xterm_mod > 1 {
                Some(format!("\x1b[27;{}u", xterm_mod).into_bytes())
            } else {
                Some(b"\x1b[27u".to_vec())
            }
        }
        NamedKey::Enter if xterm_mod > 1 => Some(format!("\x1b[13;{}u", xterm_mod).into_bytes()),
        NamedKey::Tab if xterm_mod > 1 => Some(format!("\x1b[9;{}u", xterm_mod).into_bytes()),
        NamedKey::Backspace if xterm_mod > 1 => {
            Some(format!("\x1b[127;{}u", xterm_mod).into_bytes())
        }
        _ => None,
    }
}

fn arrow_seq(letter: u8, xterm_mod: u8, app_cursor: bool) -> Vec<u8> {
    if xterm_mod > 1 {
        format!("\x1b[1;{}{}", xterm_mod, letter as char).into_bytes()
    } else if app_cursor {
        vec![0x1B, b'O', letter]
    } else {
        vec![0x1B, b'[', letter]
    }
}

fn fn_ss3_or_csi(letter: u8, xterm_mod: u8) -> Vec<u8> {
    if xterm_mod > 1 {
        format!("\x1b[1;{}{}", xterm_mod, letter as char).into_bytes()
    } else {
        vec![0x1B, b'O', letter]
    }
}

fn tilde_seq(num: u8, xterm_mod: u8) -> Vec<u8> {
    if xterm_mod > 1 {
        format!("\x1b[{};{}~", num, xterm_mod).into_bytes()
    } else {
        format!("\x1b[{}~", num).into_bytes()
    }
}

fn ctrl_char_to_byte(ch: char) -> Option<u8> {
    match ch.to_ascii_lowercase() {
        'a'..='z' => Some((ch.to_ascii_lowercase() as u8) - b'a' + 1),
        '@' | ' ' => Some(0x00),
        '[' => Some(0x1B),
        '\\' => Some(0x1C),
        ']' => Some(0x1D),
        '^' => Some(0x1E),
        '_' | '/' => Some(0x1F),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_sgr_and_legacy_mouse_events() {
        let sgr_press =
            encode_mouse_event(0, 9, 4, true, false, ModifiersState::empty(), true).unwrap();
        assert_eq!(sgr_press, b"\x1b[<0;10;5M");

        let sgr_release =
            encode_mouse_event(0, 9, 4, false, false, ModifiersState::empty(), true).unwrap();
        assert_eq!(sgr_release, b"\x1b[<0;10;5m");

        let legacy_press =
            encode_mouse_event(0, 0, 0, true, false, ModifiersState::empty(), false).unwrap();
        assert_eq!(legacy_press, vec![0x1B, b'[', b'M', 32, 33, 33]);
    }

    #[test]
    fn ignores_dead_keys_for_ime_composition() {
        let action = translate_key_parts(
            &Key::Dead(Some('´')),
            Some("´"),
            ModifiersState::empty(),
            TerminalModes::default(),
        );
        assert_eq!(action, InputAction::None);

        let action_none = translate_key_parts(
            &Key::Dead(None),
            None,
            ModifiersState::empty(),
            TerminalModes::default(),
        );
        assert_eq!(action_none, InputAction::None);
    }

    #[test]
    fn workspace_and_prompt_shortcuts() {
        let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
        let ctrl_alt = ModifiersState::CONTROL | ModifiersState::ALT;
        let modes = TerminalModes::default();

        assert_eq!(
            translate_key_parts(&Key::Character("z".into()), None, ctrl_shift, modes),
            InputAction::TogglePaneZoom
        );
        assert_eq!(
            translate_key_parts(&Key::Named(NamedKey::PageUp), None, ctrl_shift, modes),
            InputAction::JumpPrevPrompt
        );
        assert_eq!(
            translate_key_parts(&Key::Named(NamedKey::PageDown), None, ctrl_shift, modes),
            InputAction::JumpNextPrompt
        );
        assert_eq!(
            translate_key_parts(&Key::Named(NamedKey::ArrowRight), None, ctrl_alt, modes),
            InputAction::ResizePane(FocusDir::Right)
        );
        assert_eq!(
            translate_key_parts(&Key::Character("0".into()), None, ctrl_alt, modes),
            InputAction::EqualizeSplits
        );
    }
}
