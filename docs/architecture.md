# Architecture Overview

`ttyphon` is a single-binary Linux terminal emulator with minimal runtime dependencies (`libc`, `libgcc_s`, `fontconfig`, plus dynamically loaded Wayland/X11/OpenGL libraries).

## Module Map

```text
src/
├── main.rs                # Minimal entrypoint (delegates to cli + app)
├── cli.rs                 # CLI flags (--opacity, --mcp, --ipc-call, --shell-integration, -V)
├── app/
│   ├── mod.rs             # App state, PTY event forwarding, cursor blink & IME cursor area
│   ├── events.rs          # winit ApplicationHandler<AppEvent> loop & input/mouse/overlay handlers
│   └── ipc_handler.rs     # JSON IPC request dispatcher & async wait_command manager
├── pty.rs                 # POSIX PTY allocation, child exec, TIOCSWINSZ, /proc CWD & fg process detection
├── terminal/
│   ├── mod.rs             # Terminal state, viewport, search, OSC 133 blocks, grapheme store
│   ├── cell.rs            # Cell, CellFlags, UnderlineStyle, CursorShape, Color/Rgb
│   ├── grid.rs            # Row { cells, wrapped }, scroll ops & soft-wrap resize reflow
│   ├── parser.rs          # vte::Perform, SGR 4:x/58/59, DECSCUSR, OSC 7/8/9/52/133/777
│   ├── graphics.rs        # Kitty Graphics Protocol APC splitter, PNG/zlib decode & placement store
│   ├── palette.rs         # ANSI 16/256/TrueColor color resolution
│   └── selection.rs       # Char/word/line selection & soft-wrap-aware copy
├── workspace.rs           # Tabs, binary split tree, divider drag/resize, Pane Zoom, activity flags
├── renderer/
│   ├── mod.rs             # Renderer trait, RenderFrame, procedural curly underline rasterizer
│   ├── font.rs            # cosmic-text shaping (HarfBuzz ligatures, grapheme clusters, fallback, color emoji)
│   ├── atlas.rs           # RGBA8 GlyphAtlasPacker (monochrome + RGBA glyphs + curly sprite)
│   ├── gpu.rs             # OpenGL 3.3 / GLES 3.0 instanced renderer, premultiplied alpha & inline textures
│   └── cpu.rs             # Native CPU softbuffer fallback renderer
├── input.rs               # Configurable KeyMap, Kitty Keyboard Protocol & mouse tracking encoders
├── config.rs              # TOML configuration, built-in theme presets & hot-reload watcher
├── preferences.rs         # Live Preferences dialog state & layout
├── palette_cmd.rs         # Fuzzy Command Palette state & ranking
├── menu.rs                # Top menu bar & popup context menus
├── i18n.rs                # Compile-time checked UI strings (en-US, pt-BR, es-ES, fr-FR, de-DE)
├── clipboard.rs           # Linux CLIPBOARD + PRIMARY integration (arboard)
├── ipc.rs                 # Local Unix domain socket server (0600) & shell integration scripts
└── mcp.rs                 # Built-in MCP JSON-RPC 2.0 stdio server bridging to IPC
```

## Data Flow

```text
Shell / Child Process
        │  (bytes via POSIX PTY master fd)
        ▼
  PTY Reader Thread ──► AppEvent::PtyOutput ──► Terminal::process_bytes()
                                                   ├── Kitty Graphics APC splitter
                                                   ├── vte::Parser -> Grid / Reflow / OSC 133
                                                   └── Responses -> PTY write
                                                          │
                                                          ▼
  winit RedrawRequested ──► RenderFrame ──► GpuRenderer (OpenGL/GLES) or CpuRenderer (softbuffer)
                                              ├── cosmic-text shaping + GlyphAtlasPacker
                                              ├── Premultiplied alpha background + chrome pass
                                              └── Instanced quads + inline image textures + overlays
```

## Key Design Principles

1. **Zero-idle CPU usage:** `about_to_wait` uses `ControlFlow::Wait` when idle and switches to `ControlFlow::WaitUntil` only when the cursor is actively blinking (window focused) or an MCP `wait_command` timeout is pending.
2. **Backend parity:** Features are implemented across both `GpuRenderer` and `CpuRenderer` so `ttyphon` works reliably even inside VMs, headless remote sessions, or minimal drivers.
3. **Strict lint & test baseline:** Every PR must pass `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, and `make check-packaging`.
