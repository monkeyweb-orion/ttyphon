# Changelog

All notable changes to `ttyphon` will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.0] - 2026-12-02

### Added
- **Reflow on Resize:** Soft-wrapped lines (`Row.wrapped`) reflow cleanly across scrollback and viewport while preserving cursor position, wide characters, and `OSC 133` command blocks; soft-wrapped selections copy without artificial newlines.
- **Cursor Styles & Blinking:** Full `DECSCUSR` (`CSI 0..6 SP q`) and `DECSET ?12` support with configurable `cursor_style`, `cursor_blink`, and `cursor_blink_interval_ms` plus zero-idle CPU scheduling.
- **Modern Underlines:** `SGR 4:0..5` (single, double, curly, dotted, dashed), `SGR 21`, and independent underline colors (`SGR 58` / `59`) with a procedural anti-aliased curly underline sprite in both GPU and CPU renderers.
- **IME & Dead-Key Composition:** Native `WindowEvent::Ime` handling with dynamic cursor area tracking and inline preedit rendering.
- **Workspace Productivity:** Mouse-drag and keyboard (`Ctrl+Alt+Arrows`) split divider resizing, split equalization (`Ctrl+Alt+0` / double-click), **Pane Zoom** (`Ctrl+Shift+Z`), `CWD` inheritance (`OSC 7` + `/proc/<pid>/cwd`) + `-d/--working-directory`, `OSC 133` prompt navigation (`Ctrl+Shift+PageUp/Down`) with status gutter markers, tab renaming (`Ctrl+Shift+R`), inactive tab activity indicators, and foreground-process close confirmation.
- **Power-User Customization:** Fuzzy **Command Palette** (`Ctrl+Shift+P`), customizable `[keybindings]` in `ttyphon.toml`, and full background transparency (`opacity` `0.0..=1.0`, `transparent_chrome`, `--opacity`, X11/Wayland transparent GL visual selection, and exact premultiplied alpha blending).
- **AI / MCP & Inline Graphics:** Expanded built-in MCP server to **9 tools** (adding `ttyphon_list_commands`, `ttyphon_new_tab`, `ttyphon_split_pane`, and async `ttyphon_wait_command`), interactive UI approval modal for `execute: true` requests, and **Kitty Graphics Protocol** inline image rendering (RGB/RGBA/PNG, zlib, chunked transfers) on both GPU and CPU backends.
- **Advanced Typography:** Grapheme clusters (combining accents, variation selectors, ZWJ emojis) and HarfBuzz programming ligatures (`[terminal] ligatures = true`).
- **Linux Packaging & CLI:** Added `-V/--version`, `LICENSE` (MIT), FreeDesktop `.desktop`, SVG icon, AppStream MetaInfo XML, `ttyphon.terminfo`, `ttyphon(1)` manpage, bash/zsh/fish completions, `Makefile`, Debian `.deb`, RPM `.spec`, Arch `PKGBUILD`, AppImage builder, and GitHub Actions CI/Release workflows.

## [0.1.0] - 2026-11-27

### Added
- Initial Linux terminal emulator written from scratch in Rust with POSIX PTY, grid/scrollback/alternate screen, selection, mouse tracking, scrollback search, tabs & splits, TOML hot-reload config, 5-language UI (`en-US`, `pt-BR`, `es-ES`, `fr-FR`, `de-DE`), live Preferences panel, hybrid OpenGL GPU + CPU `softbuffer` renderer, `OSC 7/8/9/52/133/777`, Kitty Keyboard Protocol, Synchronized Output (`?2026`), and initial opt-in IPC/MCP bridge.
