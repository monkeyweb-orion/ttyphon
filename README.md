<p align="center">
  <img src="packaging/linux/ttyphon.png" alt="ttyphon mascot" width="128" height="128" />
</p>

# ttyphon

[![CI](https://github.com/monkeyweb-orion/ttyphon/actions/workflows/ci.yml/badge.svg)](https://github.com/monkeyweb-orion/ttyphon/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Platform: Linux](https://img.shields.io/badge/Platform-Linux%20(Wayland%20%2F%20X11)-informational.svg)](#installation)
[![Rust](https://img.shields.io/badge/Built%20with-Rust-orange.svg)](https://www.rust-lang.org/)

> **Leia em Português:** [README.pt-BR.md](README.pt-BR.md)

A modern Linux terminal emulator built from scratch in Rust with a custom terminal engine, hybrid **OpenGL GPU / CPU (`softbuffer`)** rendering, native typography with programming ligatures and grapheme clusters, tabs and resizable splits, full background transparency, inline images (**Kitty Graphics Protocol**), semantic shell integration (`OSC 133`), and a **built-in MCP (Model Context Protocol) server** for AI-assisted workflows.

---

## Highlights

- **Hybrid GPU + CPU Rendering:** Hardware-accelerated OpenGL 3.3 / GLES 3.0 instanced renderer (`glutin` + `glow`) with automatic fallback to native CPU `softbuffer` when no GPU is available (or `--cpu`).
- **True Background Transparency (`0.0..=1.0`):** Exact premultiplied alpha blending for crisp anti-aliased text over transparent Wayland/X11 surfaces, configurable `--opacity`, live Preferences slider, and optional `transparent_chrome` for translucent menu & tab bars.
- **Modern Terminal Engine:** Pure Linux/POSIX PTY, automatic text reflow on resize, scrollback search (`Ctrl+Shift+F`), grapheme clusters (combining marks, variation selectors, ZWJ emojis), HarfBuzz programming ligatures (`cosmic-text`), `DECSCUSR` / `?12` cursor styles & blink, `SGR 4:x` / `58` / `59` modern underlines (including anti-aliased curly underlines), Synchronized Output (`?2026`), Kitty Keyboard Protocol, IME / dead-key composition, `OSC 8` hyperlinks, `OSC 52` clipboard, and `OSC 9`/`777` desktop notifications.
- **Inline Images:** Full Kitty Graphics Protocol (`a=q/t/T/p/d`, RGB/RGBA/PNG, zlib compression, chunked transfers) working in both GPU and CPU renderers.
- **Workspace Productivity:** Native tabs with rename (`Ctrl+Shift+R`) and activity dots, horizontal/vertical splits with mouse drag & keyboard resize (`Ctrl+Alt+Arrows`), equalize (`Ctrl+Alt+0`), **Pane Zoom** (`Ctrl+Shift+Z`), `CWD` inheritance (`OSC 7` + `/proc`), `OSC 133` prompt jumping (`Ctrl+Shift+PageUp/Down`) with status gutter markers, and foreground-process close confirmation.
- **Power-User UX & Multi-Language UI:** Searchable **Command Palette** (`Ctrl+Shift+P`), live **Preferences** panel (`Ctrl+,`), hot-reloaded TOML configuration with custom `[keybindings]`, and built-in localization in **English, Português (BR), Español, Français, and Deutsch**.
- **Built-in AI / MCP Server:** Opt-in local Unix socket (`0600`) + `ttyphon --mcp` stdio server exposing **9 tools** (list/read panes & scrollback, semantic `OSC 133` command history, wait for command completion, open tabs/splits, and send text with **interactive UI approval**).

---

## Documentation

| Guide | Description |
|---|---|
| **[Configuration & Keybindings](docs/configuration.md)** | Complete `ttyphon.toml` reference, transparency options, built-in themes, and all customizable `[keybindings]` actions |
| **[AI & MCP Server Guide](docs/mcp.md)** | Connecting Claude Desktop, Cursor, Zed, or Gemini CLI, all 9 MCP tools, `--ipc-call`, and security model |
| **[Architecture Overview](docs/architecture.md)** | Module layout, rendering pipeline, and contributor guide |
| **[Changelog](CHANGELOG.md)** | Version history and release notes |
| **[Security Policy](SECURITY.md)** | IPC/MCP & `OSC 52` threat model and vulnerability reporting |

---

## Installation

### Prebuilt Linux Packages (GitHub Releases)

Download the latest release from the [Releases](https://github.com/monkeyweb-orion/ttyphon/releases) page:

- **Debian / Ubuntu (`.deb`):**
  ```bash
  sudo apt install ./ttyphon_0.2.0_amd64.deb
  ```
- **Fedora / RHEL / openSUSE (`.rpm`):**
  ```bash
  sudo dnf install ./ttyphon-0.2.0-1.*.x86_64.rpm
  ```
- **Universal AppImage:**
  ```bash
  chmod +x ttyphon-0.2.0-x86_64.AppImage
  ./ttyphon-0.2.0-x86_64.AppImage
  ```

### Build & Install from Source

Requires Rust (`cargo`, 1.80+) and `ncurses` (`tic` for compiling `ttyphon.terminfo`).

```bash
git clone https://github.com/monkeyweb-orion/ttyphon.git
cd ttyphon

# User-local install (~/.local/bin, desktop entry, SVG icon, terminfo, manpage, shell completions)
make install-user

# Or system-wide install (/usr/local)
make build
sudo make install
```

Distro packaging targets included in the repository:

```bash
make deb              # Build dist/ttyphon_<ver>_<arch>.deb
make tarball          # Build dist/ttyphon-<ver>-linux-<arch>.tar.gz
make appimage         # Build dist/ttyphon-<ver>-<arch>.AppImage (requires appimagetool)
make check-packaging  # Validate .desktop, AppStream metainfo, and terminfo
```

Recipes for **RPM** (`packaging/rpm/ttyphon.spec`) and **Arch Linux / AUR** (`packaging/arch/PKGBUILD`) are also included.

---

## Quick Start

```bash
ttyphon                     # Auto GPU OpenGL renderer (falls back to CPU if needed)
ttyphon --opacity 0.85      # Launch with translucent background
ttyphon --cpu               # Force CPU softbuffer renderer
ttyphon --ipc               # Enable local IPC socket for MCP / automation
ttyphon -d ~/projects       # Start shell in a specific directory
ttyphon --version           # Print version
```

### Generate Default Configuration

```bash
mkdir -p ~/.config/ttyphon
ttyphon --print-default-config > ~/.config/ttyphon/ttyphon.toml
```

Changes saved to `ttyphon.toml` are hot-reloaded automatically. You can also adjust most settings live inside **Preferences (`Ctrl+,`)**.

### Enable Shell Integration (`OSC 133` + `OSC 7`)

Add one of the following lines to your shell startup file to enable prompt jumping, command status markers, CWD inheritance, and `ttyphon_last_command` / `ttyphon_wait_command` in MCP:

```bash
# Bash (~/.bashrc)
eval "$(ttyphon --shell-integration bash)"

# Zsh (~/.zshrc)
eval "$(ttyphon --shell-integration zsh)"

# Fish (~/.config/fish/config.fish)
ttyphon --shell-integration fish | source
```

### Connect Any MCP AI Client

Start `ttyphon --ipc` (or set `[ipc] enabled = true` in `ttyphon.toml`) and register `ttyphon` in your MCP client:

```json
{
  "mcpServers": {
    "ttyphon": {
      "command": "ttyphon",
      "args": ["--mcp"]
    }
  }
}
```

See [docs/mcp.md](docs/mcp.md) for all 9 tools, examples, and the interactive UI approval workflow.

---

## Default Keybindings

| Action | Shortcut |
|---|---|
| Command Palette | `Ctrl+Shift+P` |
| Preferences | `Ctrl+,` |
| New Tab / Rename Tab / Close Pane | `Ctrl+Shift+T` / `Ctrl+Shift+R` / `Ctrl+Shift+W` |
| Split Horizontal / Vertical | `Ctrl+Shift+D` / `Ctrl+Shift+E` |
| Toggle Pane Zoom | `Ctrl+Shift+Z` |
| Switch Pane Focus / Resize Split / Equalize | `Ctrl+Shift+Arrows` / `Ctrl+Alt+Arrows` / `Ctrl+Alt+0` |
| Switch Tabs | `Ctrl+Tab` / `Ctrl+Shift+Tab` / `Alt+1..9` |
| Search Scrollback | `Ctrl+Shift+F` |
| Jump Previous / Next Prompt (`OSC 133`) | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| Copy Last Command & Output (`OSC 133`) | `Ctrl+Shift+G` |
| Copy / Paste | `Ctrl+Shift+C` / `Ctrl+Shift+V` / `Shift+Insert` |
| Font Zoom In / Out / Reset | `Ctrl++` / `Ctrl+-` / `Ctrl+0` |
| Open URL (`OSC 8` / detected link) | `Ctrl+Click` |

Every shortcut can be customized or unbound under `[keybindings]` in `ttyphon.toml` — see [docs/configuration.md](docs/configuration.md).

---

## Roadmap

- Optional compositor background blur integration (Wayland/KWin/Hyprland)
- Session persistence & named workspace layouts
- Publishing to `crates.io`, AUR, Flathub, and distro repositories
- Additional terminal protocol conformance & performance benchmarks

---

## Contributing & License

Contributions, bug reports, and ideas are very welcome! Please read [CONTRIBUTING.md](CONTRIBUTING.md) and our [Code of Conduct](CODE_OF_CONDUCT.md) before opening a pull request.

Licensed under the [MIT License](LICENSE).
