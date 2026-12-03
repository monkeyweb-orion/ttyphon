# Configuration & Keybindings Guide

`ttyphon` reads its configuration from:

1. Explicit `--config <PATH>` CLI flag, or
2. `$XDG_CONFIG_HOME/ttyphon/ttyphon.toml`, or
3. `~/.config/ttyphon/ttyphon.toml`

Changes saved to the file are **hot-reloaded automatically** while `ttyphon` is running. You can also edit most options live using **Preferences (`Ctrl+,`)** and save them directly to `ttyphon.toml` with `Ctrl+S`.

To generate a fresh default config:

```bash
mkdir -p ~/.config/ttyphon
ttyphon --print-default-config > ~/.config/ttyphon/ttyphon.toml
```

---

## Complete `ttyphon.toml` Reference

### `[window]`

| Key | Type | Default | Description |
|---|---|---|---|
| `width` | `u32` | `960` | Initial logical window width in pixels (`200..=8192`) |
| `height` | `u32` | `600` | Initial logical window height in pixels (`120..=8192`) |
| `columns` | `u16` (optional) | *(unset)* | Initial window width in terminal columns (`20..=500`); overrides `width` when set |
| `rows` | `u16` (optional) | *(unset)* | Initial window height in terminal rows (`5..=200`); overrides `height` when set |
| `padding_x` | `u32` | `8` | Horizontal inner padding in pixels (`0..=128`) |
| `padding_y` | `u32` | `8` | Vertical inner padding in pixels (`0..=128`) |
| `title` | `string` | `"ttyphon"` | Default window title |
| `show_menu_bar` | `bool` | `true` | Show top menu bar |
| `opacity` | `f32` | `1.0` | Background opacity from `0.0` (fully transparent) to `1.0` (opaque). Requires the GPU renderer and an active Wayland/X11 compositor. Text remains 100% opaque with premultiplied alpha blending. |
| `transparent_chrome` | `bool` | `true` | When `true`, the menu bar and tab bar inherit `opacity`. Set to `false` to keep the top bars opaque even with a transparent terminal background. |
| `language` | `string` | `"auto"` | UI language: `"auto"`, `"en-US"`, `"pt-BR"`, `"es-ES"`, `"fr-FR"`, or `"de-DE"` |

### `[font]`

| Key | Type | Default | Description |
|---|---|---|---|
| `family` | `string` | `""` | Font family name (e.g. `"JetBrains Mono"`, `"Fira Code"`). Empty auto-detects the system monospace font via `fontconfig`. |
| `size` | `f32` | `15.0` | Font size in pixels (`8.0..=72.0`) |

### `[terminal]`

| Key | Type | Default | Description |
|---|---|---|---|
| `shell` | `string` | `""` | Shell executable path. Empty uses `$SHELL` or `/bin/sh`. |
| `scrollback` | `usize` | `10000` | Maximum scrollback lines per pane (`0..=200000`) |
| `allow_osc52` | `bool` | `true` | Allow apps (e.g. `tmux`, `neovim`) to copy to the system clipboard via `OSC 52` |
| `cursor_style` | `string` | `"block"` | Default cursor shape: `"block"`, `"bar"`, or `"underline"` (can still be changed per-app via `DECSCUSR`) |
| `cursor_blink` | `bool` | `true` | Enable cursor blinking when focused |
| `cursor_blink_interval_ms` | `u64` | `530` | Cursor blink interval in milliseconds (`150..=2000`) |
| `inherit_cwd` | `bool` | `true` | Inherit the active pane's working directory (`OSC 7` / `/proc`) when opening new tabs or splits |
| `show_prompt_markers` | `bool` | `true` | Draw subtle status markers on the left edge of `OSC 133` prompt lines (green = success, red = failure, accent = running) |
| `confirm_close_running` | `bool` | `true` | Show a confirmation dialog before closing a pane or window with an active foreground process |
| `ligatures` | `bool` | `true` | Enable HarfBuzz programming ligatures (`->`, `=>`, `!==`, `>=`, `<=`, `::`, etc.) |

### `[renderer]`

| Key | Type | Default | Description |
|---|---|---|---|
| `backend` | `string` | `"auto"` | `"auto"` (OpenGL GPU with automatic CPU fallback), `"gpu"`, or `"cpu"`. Changing this requires restarting `ttyphon`. |

### `[colors]`

All color values accept `#RRGGBB` or `RRGGBB` hex strings.

| Key | Default (Tokyo Night) | Description |
|---|---|---|
| `foreground` | `"#C0CAF5"` | Default text color |
| `background` | `"#16161E"` | Default background color |
| `cursor` | `"#7AA2F7"` | Cursor and UI accent color |
| `selection_bg` | `"#33467C"` | Selection background color |
| `selection_fg` | `"#C0CAF5"` | Selection foreground color |
| `ansi` | *(16-color array)* | Optional array of up to 16 hex strings overriding ANSI palette indices `0..15` |

Built-in theme presets available in **Preferences (`Ctrl+,`)** and **Command Palette (`Ctrl+Shift+P`)**:
- **Tokyo Night**
- **Catppuccin Mocha**
- **Dracula**
- **Gruvbox Dark**
- **Solarized Light**
- **Matrix** (`#00FF41` green text on `#000000` black background)

### `[ipc]`

| Key | Type | Default | Description |
|---|---|---|---|
| `enabled` | `bool` | `false` | Enable the local user-only (`0600`) Unix socket for IPC/MCP |
| `allow_execute` | `bool` | `false` | Allow external IPC/MCP clients to execute commands (`execute = true`) without interactive UI confirmation |
| `prompt_on_execute` | `bool` | `true` | When `allow_execute = false`, show an interactive approval dialog inside `ttyphon` when an MCP client requests `execute = true` |

---

## Customizing `[keybindings]`

Override any shortcut or unbind defaults by mapping `"Modifiers+Key"` to an action name (or `"none"` / `"unbind"` to disable it):

```toml
[keybindings]
"Ctrl+Shift+P" = "command_palette"
"Ctrl+Shift+N" = "new_tab"
"Ctrl+Shift+D" = "split_horizontal"
"Ctrl+Shift+E" = "split_vertical"
"Alt+1" = "none"
```

### Supported Modifiers & Key Names

- **Modifiers:** `Ctrl` (`Control`), `Shift`, `Alt` (`Meta`)
- **Named keys:** `Tab`, `Enter` (`Return`), `Escape` (`Esc`), `Backspace`, `Space`, `Insert` (`Ins`), `Delete` (`Del`), `Home`, `End`, `PageUp` (`PgUp`), `PageDown` (`PgDn`), `ArrowLeft` (`Left`), `ArrowRight` (`Right`), `ArrowUp` (`Up`), `ArrowDown` (`Down`), `Plus`, `Minus`, `Comma`, `F1`..`F12`, or any single character.

### All Supported Action Names

| Action Name | Default Shortcut | Description |
|---|---|---|
| `copy` | `Ctrl+Shift+C` | Copy selection to clipboard |
| `paste` | `Ctrl+Shift+V`, `Shift+Insert` | Paste from clipboard |
| `new_tab` | `Ctrl+Shift+T` | Open a new tab |
| `close_pane` | `Ctrl+Shift+W` | Close the active pane |
| `next_tab` | `Ctrl+Tab` | Switch to next tab |
| `prev_tab` | `Ctrl+Shift+Tab` | Switch to previous tab |
| `select_tab_1` .. `select_tab_9` | `Alt+1` .. `Alt+9` | Jump directly to tab 1–9 |
| `split_horizontal` | `Ctrl+Shift+D` | Split active pane horizontally (side-by-side) |
| `split_vertical` | `Ctrl+Shift+E` | Split active pane vertically (top/bottom) |
| `focus_left` / `focus_right` / `focus_up` / `focus_down` | `Ctrl+Shift+Arrows` | Move focus between split panes |
| `resize_left` / `resize_right` / `resize_up` / `resize_down` | `Ctrl+Alt+Arrows` | Resize active split divider |
| `equalize_splits` | `Ctrl+Alt+0` | Reset all split ratios in the active tab to 50/50 |
| `toggle_pane_zoom` | `Ctrl+Shift+Z` | Maximize or restore the active pane |
| `jump_prev_prompt` | `Ctrl+Shift+PageUp` | Scroll to previous `OSC 133` prompt |
| `jump_next_prompt` | `Ctrl+Shift+PageDown` | Scroll to next `OSC 133` prompt |
| `toggle_search` | `Ctrl+Shift+F` | Open/close scrollback search |
| `command_palette` | `Ctrl+Shift+P` | Open Command Palette |
| `rename_tab` | `Ctrl+Shift+R` | Rename the active tab |
| `copy_last_command` | `Ctrl+Shift+G` | Copy the last `OSC 133` command, output, and exit code |
| `open_preferences` | `Ctrl+,` | Open live Preferences dialog |
| `scroll_up` / `scroll_down` | `Shift+PageUp` / `Shift+PageDown` | Scroll viewport by 10 lines |
| `zoom_in` / `zoom_out` / `zoom_reset` | `Ctrl++` (`Ctrl+=`) / `Ctrl+-` / `Ctrl+0` | Adjust or reset font size |
| `none` / `unbind` | — | Remove a default keybinding |
