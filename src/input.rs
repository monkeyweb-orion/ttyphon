use std::collections::{BTreeMap, HashMap};

use winit::event::{KeyEvent, MouseButton};
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::terminal::TerminalModes;
use crate::workspace::{FocusDir, SplitDirection};

/// Terminal-local shortcut or bytes to transmit to the PTY.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    OpenCommandPalette,
    RenameTab,
    CopyLastCommand,
    OpenPreferences,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum BindKey {
    Char(String),
    Named(NamedKey),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct KeyCombo {
    ctrl: bool,
    shift: bool,
    alt: bool,
    key: BindKey,
}

/// Configurable shortcut lookup table built from built-in defaults plus `[keybindings]` TOML overrides.
#[derive(Debug, Clone)]
pub struct KeyMap {
    bindings: HashMap<KeyCombo, InputAction>,
}

impl Default for KeyMap {
    fn default() -> Self {
        Self::from_overrides(&BTreeMap::new())
    }
}

impl KeyMap {
    pub fn from_overrides(overrides: &BTreeMap<String, String>) -> Self {
        let mut bindings = default_bindings();
        for (combo_str, action_str) in overrides {
            let Some(combo) = parse_key_combo(combo_str) else {
                eprintln!("Warning: ignoring invalid keybinding '{combo_str}'");
                continue;
            };
            let trimmed = action_str.trim().to_ascii_lowercase();
            if trimmed == "none" || trimmed == "unbind" || trimmed.is_empty() {
                bindings.remove(&combo);
            } else if let Some(action) = parse_action_name(&trimmed) {
                bindings.insert(combo, action);
            } else {
                eprintln!("Warning: unknown keybinding action '{action_str}' for '{combo_str}'");
            }
        }
        Self { bindings }
    }

    pub(crate) fn lookup(&self, logical_key: &Key, mods: ModifiersState) -> Option<InputAction> {
        let key = match logical_key {
            Key::Character(s) => BindKey::Char(s.to_ascii_lowercase()),
            Key::Named(n) => BindKey::Named(*n),
            _ => return None,
        };
        let combo = KeyCombo {
            ctrl: mods.control_key(),
            shift: mods.shift_key(),
            alt: mods.alt_key(),
            key,
        };
        if let Some(action) = self.bindings.get(&combo) {
            return Some(action.clone());
        }
        // Fallback: for characters like `+` where Shift may be reported alongside Ctrl+`+`
        if combo.shift {
            if let BindKey::Char(ref c) = combo.key {
                if matches!(c.as_str(), "+" | "=" | "-" | "_" | ",") {
                    let unshifted = KeyCombo {
                        shift: false,
                        ..combo
                    };
                    if let Some(action) = self.bindings.get(&unshifted) {
                        return Some(action.clone());
                    }
                }
            }
        }
        None
    }
}

fn default_bindings() -> HashMap<KeyCombo, InputAction> {
    let entries: &[(&str, InputAction)] = &[
        ("Ctrl+Shift+C", InputAction::Copy),
        ("Ctrl+Shift+V", InputAction::Paste),
        ("Ctrl+Shift+T", InputAction::NewTab),
        ("Ctrl+Shift+W", InputAction::ClosePane),
        (
            "Ctrl+Shift+D",
            InputAction::SplitPane(SplitDirection::Horizontal),
        ),
        (
            "Ctrl+Shift+E",
            InputAction::SplitPane(SplitDirection::Vertical),
        ),
        ("Ctrl+Shift+Z", InputAction::TogglePaneZoom),
        ("Ctrl+Shift+F", InputAction::ToggleSearch),
        ("Ctrl+Shift+P", InputAction::OpenCommandPalette),
        ("Ctrl+Shift+R", InputAction::RenameTab),
        ("Ctrl+Shift+G", InputAction::CopyLastCommand),
        ("Ctrl+Shift+Tab", InputAction::PrevTab),
        (
            "Ctrl+Shift+ArrowLeft",
            InputAction::FocusPane(FocusDir::Left),
        ),
        (
            "Ctrl+Shift+ArrowRight",
            InputAction::FocusPane(FocusDir::Right),
        ),
        ("Ctrl+Shift+ArrowUp", InputAction::FocusPane(FocusDir::Up)),
        (
            "Ctrl+Shift+ArrowDown",
            InputAction::FocusPane(FocusDir::Down),
        ),
        ("Ctrl+Shift+PageUp", InputAction::JumpPrevPrompt),
        ("Ctrl+Shift+PageDown", InputAction::JumpNextPrompt),
        (
            "Ctrl+Alt+ArrowLeft",
            InputAction::ResizePane(FocusDir::Left),
        ),
        (
            "Ctrl+Alt+ArrowRight",
            InputAction::ResizePane(FocusDir::Right),
        ),
        ("Ctrl+Alt+ArrowUp", InputAction::ResizePane(FocusDir::Up)),
        (
            "Ctrl+Alt+ArrowDown",
            InputAction::ResizePane(FocusDir::Down),
        ),
        ("Ctrl+Alt+0", InputAction::EqualizeSplits),
        ("Ctrl+Tab", InputAction::NextTab),
        ("Shift+Insert", InputAction::Paste),
        ("Shift+PageUp", InputAction::ScrollUp(10)),
        ("Shift+PageDown", InputAction::ScrollDown(10)),
        ("Ctrl++", InputAction::ZoomIn),
        ("Ctrl+=", InputAction::ZoomIn),
        ("Ctrl+-", InputAction::ZoomOut),
        ("Ctrl+0", InputAction::ZoomReset),
        ("Ctrl+,", InputAction::OpenPreferences),
        ("Alt+1", InputAction::SelectTab(0)),
        ("Alt+2", InputAction::SelectTab(1)),
        ("Alt+3", InputAction::SelectTab(2)),
        ("Alt+4", InputAction::SelectTab(3)),
        ("Alt+5", InputAction::SelectTab(4)),
        ("Alt+6", InputAction::SelectTab(5)),
        ("Alt+7", InputAction::SelectTab(6)),
        ("Alt+8", InputAction::SelectTab(7)),
        ("Alt+9", InputAction::SelectTab(8)),
    ];

    let mut map = HashMap::with_capacity(entries.len());
    for (spec, act) in entries {
        if let Some(combo) = parse_key_combo(spec) {
            map.insert(combo, act.clone());
        }
    }
    map
}

fn parse_key_combo(spec: &str) -> Option<KeyCombo> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Handle trailing `+` as literal Plus key (e.g. "Ctrl++" or "Ctrl+Shift++")
    let (prefix, explicit_plus) = if let Some(rest) = trimmed.strip_suffix("++") {
        (rest, true)
    } else if trimmed == "+" {
        ("", true)
    } else {
        (trimmed, false)
    };

    let mut ctrl = false;
    let mut shift = false;
    let mut alt = false;
    let mut key_token: Option<String> = if explicit_plus {
        Some("+".to_string())
    } else {
        None
    };

    for part in prefix.split('+').filter(|p| !p.is_empty()) {
        let lower = part.trim().to_ascii_lowercase();
        match lower.as_str() {
            "ctrl" | "control" => ctrl = true,
            "shift" => shift = true,
            "alt" | "meta" => alt = true,
            _ => key_token = Some(lower),
        }
    }

    let token = key_token?;
    let key = match token.as_str() {
        "tab" => BindKey::Named(NamedKey::Tab),
        "enter" | "return" => BindKey::Named(NamedKey::Enter),
        "escape" | "esc" => BindKey::Named(NamedKey::Escape),
        "backspace" => BindKey::Named(NamedKey::Backspace),
        "space" => BindKey::Named(NamedKey::Space),
        "insert" | "ins" => BindKey::Named(NamedKey::Insert),
        "delete" | "del" => BindKey::Named(NamedKey::Delete),
        "home" => BindKey::Named(NamedKey::Home),
        "end" => BindKey::Named(NamedKey::End),
        "pageup" | "pgup" => BindKey::Named(NamedKey::PageUp),
        "pagedown" | "pgdn" => BindKey::Named(NamedKey::PageDown),
        "arrowleft" | "left" => BindKey::Named(NamedKey::ArrowLeft),
        "arrowright" | "right" => BindKey::Named(NamedKey::ArrowRight),
        "arrowup" | "up" => BindKey::Named(NamedKey::ArrowUp),
        "arrowdown" | "down" => BindKey::Named(NamedKey::ArrowDown),
        "plus" => BindKey::Char("+".to_string()),
        "minus" => BindKey::Char("-".to_string()),
        "comma" => BindKey::Char(",".to_string()),
        "f1" => BindKey::Named(NamedKey::F1),
        "f2" => BindKey::Named(NamedKey::F2),
        "f3" => BindKey::Named(NamedKey::F3),
        "f4" => BindKey::Named(NamedKey::F4),
        "f5" => BindKey::Named(NamedKey::F5),
        "f6" => BindKey::Named(NamedKey::F6),
        "f7" => BindKey::Named(NamedKey::F7),
        "f8" => BindKey::Named(NamedKey::F8),
        "f9" => BindKey::Named(NamedKey::F9),
        "f10" => BindKey::Named(NamedKey::F10),
        "f11" => BindKey::Named(NamedKey::F11),
        "f12" => BindKey::Named(NamedKey::F12),
        other if other.chars().count() == 1 => BindKey::Char(other.to_string()),
        _ => return None,
    };

    Some(KeyCombo {
        ctrl,
        shift,
        alt,
        key,
    })
}

fn parse_action_name(name: &str) -> Option<InputAction> {
    match name {
        "copy" => Some(InputAction::Copy),
        "paste" => Some(InputAction::Paste),
        "new_tab" => Some(InputAction::NewTab),
        "close_pane" => Some(InputAction::ClosePane),
        "next_tab" => Some(InputAction::NextTab),
        "prev_tab" => Some(InputAction::PrevTab),
        "split_horizontal" => Some(InputAction::SplitPane(SplitDirection::Horizontal)),
        "split_vertical" => Some(InputAction::SplitPane(SplitDirection::Vertical)),
        "focus_left" => Some(InputAction::FocusPane(FocusDir::Left)),
        "focus_right" => Some(InputAction::FocusPane(FocusDir::Right)),
        "focus_up" => Some(InputAction::FocusPane(FocusDir::Up)),
        "focus_down" => Some(InputAction::FocusPane(FocusDir::Down)),
        "resize_left" => Some(InputAction::ResizePane(FocusDir::Left)),
        "resize_right" => Some(InputAction::ResizePane(FocusDir::Right)),
        "resize_up" => Some(InputAction::ResizePane(FocusDir::Up)),
        "resize_down" => Some(InputAction::ResizePane(FocusDir::Down)),
        "equalize_splits" => Some(InputAction::EqualizeSplits),
        "toggle_pane_zoom" => Some(InputAction::TogglePaneZoom),
        "jump_prev_prompt" => Some(InputAction::JumpPrevPrompt),
        "jump_next_prompt" => Some(InputAction::JumpNextPrompt),
        "toggle_search" => Some(InputAction::ToggleSearch),
        "command_palette" => Some(InputAction::OpenCommandPalette),
        "rename_tab" => Some(InputAction::RenameTab),
        "copy_last_command" => Some(InputAction::CopyLastCommand),
        "open_preferences" => Some(InputAction::OpenPreferences),
        "scroll_up" => Some(InputAction::ScrollUp(10)),
        "scroll_down" => Some(InputAction::ScrollDown(10)),
        "zoom_in" => Some(InputAction::ZoomIn),
        "zoom_out" => Some(InputAction::ZoomOut),
        "zoom_reset" => Some(InputAction::ZoomReset),
        _ => {
            if let Some(num) = name.strip_prefix("select_tab_") {
                if let Ok(idx) = num.parse::<usize>() {
                    if (1..=9).contains(&idx) {
                        return Some(InputAction::SelectTab(idx - 1));
                    }
                }
            }
            None
        }
    }
}

/// Translates a winit keyboard press + active modifiers using a configurable `KeyMap`
/// into either a local shortcut or the VT/ANSI byte sequence expected by Linux shells.
pub fn translate_key(
    event: &KeyEvent,
    mods: ModifiersState,
    modes: TerminalModes,
    keymap: &KeyMap,
) -> InputAction {
    translate_key_parts(
        &event.logical_key,
        event.text.as_deref(),
        mods,
        modes,
        keymap,
    )
}

pub(crate) fn translate_key_parts(
    logical_key: &Key,
    event_text: Option<&str>,
    mods: ModifiersState,
    modes: TerminalModes,
    keymap: &KeyMap,
) -> InputAction {
    if let Some(action) = keymap.lookup(logical_key, mods) {
        return action;
    }

    let ctrl = mods.control_key();
    let alt = mods.alt_key();
    let shift = mods.shift_key();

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
                NamedKey::Enter => b"\r".to_vec(),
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
        let km = KeyMap::default();
        let action = translate_key_parts(
            &Key::Dead(Some('´')),
            Some("´"),
            ModifiersState::empty(),
            TerminalModes::default(),
            &km,
        );
        assert_eq!(action, InputAction::None);

        let action_none = translate_key_parts(
            &Key::Dead(None),
            None,
            ModifiersState::empty(),
            TerminalModes::default(),
            &km,
        );
        assert_eq!(action_none, InputAction::None);
    }

    #[test]
    fn workspace_and_prompt_shortcuts() {
        let km = KeyMap::default();
        let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
        let ctrl_alt = ModifiersState::CONTROL | ModifiersState::ALT;
        let modes = TerminalModes::default();

        assert_eq!(
            translate_key_parts(&Key::Character("z".into()), None, ctrl_shift, modes, &km),
            InputAction::TogglePaneZoom
        );
        assert_eq!(
            translate_key_parts(&Key::Character("p".into()), None, ctrl_shift, modes, &km),
            InputAction::OpenCommandPalette
        );
        assert_eq!(
            translate_key_parts(&Key::Character("r".into()), None, ctrl_shift, modes, &km),
            InputAction::RenameTab
        );
        assert_eq!(
            translate_key_parts(&Key::Named(NamedKey::PageUp), None, ctrl_shift, modes, &km),
            InputAction::JumpPrevPrompt
        );
        assert_eq!(
            translate_key_parts(
                &Key::Named(NamedKey::PageDown),
                None,
                ctrl_shift,
                modes,
                &km
            ),
            InputAction::JumpNextPrompt
        );
        assert_eq!(
            translate_key_parts(
                &Key::Named(NamedKey::ArrowRight),
                None,
                ctrl_alt,
                modes,
                &km
            ),
            InputAction::ResizePane(FocusDir::Right)
        );
        assert_eq!(
            translate_key_parts(&Key::Character("0".into()), None, ctrl_alt, modes, &km),
            InputAction::EqualizeSplits
        );
    }

    #[test]
    fn custom_toml_keybindings_override_and_unbind() {
        let mut overrides = BTreeMap::new();
        overrides.insert("Ctrl+Shift+K".to_string(), "command_palette".to_string());
        overrides.insert("Ctrl+Shift+P".to_string(), "none".to_string());
        let km = KeyMap::from_overrides(&overrides);
        let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
        let modes = TerminalModes::default();

        assert_eq!(
            translate_key_parts(&Key::Character("k".into()), None, ctrl_shift, modes, &km),
            InputAction::OpenCommandPalette
        );
        // Unbound Ctrl+Shift+P now falls through to control byte 0x10
        assert_eq!(
            translate_key_parts(&Key::Character("p".into()), None, ctrl_shift, modes, &km),
            InputAction::SendBytes(vec![0x10])
        );
    }
}
