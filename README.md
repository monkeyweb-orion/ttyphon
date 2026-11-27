# ttyphon

Emulador de terminal Linux completo feito do zero em Rust, com motor próprio (PTY + Grid + Scrollback + Alternate Screen + Seleção + Mouse Tracking + Busca + Protocolos Modernos), abas/splits nativos, hot-reload de configuração TOML, renderização híbrida (**GPU OpenGL 3.3 / GLES 3.0** com fallback automático para **CPU `softbuffer`**) e servidor **IPC/MCP** embutido para integração agnóstica com qualquer IA.

## Arquitetura

- `src/pty.rs` — PTY Linux/POSIX puro (`posix_openpt`, `grantpt`, `unlockpt`, `ptsname_r`, `fork`, `setsid`, `TIOCSCTTY`, `TIOCSWINSZ` / `SIGWINCH`, exporta `TERM_PROGRAM=ttyphon` e `TTYPHON_SOCKET`).
- `src/terminal/` — Estado do terminal (`cell.rs`, `palette.rs`, `selection.rs`, `mod.rs`):
  - Grid de células, cores ANSI 16 / 256 / TrueColor RGB, scrollback configurável, busca *case-insensitive*, *alternate screen buffer*, margens de scroll, seleção por caractere/palavra/linha e *mouse tracking* (`?9`/`?1000`/`?1002`/`?1003`/`?1006` SGR).
  - **Protocolos modernos:** Synchronized Output (`?2026h`/`l`), **Kitty Keyboard Protocol** (`CSI > / < / ? / = u`), hiperlinks (`OSC 8` + detecção implícita de URLs), **Shell Integration semântica (`OSC 133` — blocos de comando/saída/exit code)**, rastreamento de diretório (`OSC 7`), clipboard (`OSC 52`) e notificações desktop (`OSC 9` / `OSC 777`).
- `src/i18n.rs` — Suporte multi-idioma (**`pt-BR`**, **`en-US`**, **`es-ES`**, **`fr-FR`**, **`de-DE`**) com detecção automática do locale do sistema (`LC_ALL`/`LANG`), flag `--lang` e troca ao vivo nas Preferências.
- `src/menu.rs` & `src/preferences.rs` — Menu próprio independente do `ttyphon` + painel interativo de **Preferências (`Ctrl+,`)** com preview ao vivo (idioma, temas, fontes instaladas no sistema, tamanho, padding, scrollback, renderizador, `OSC 52`, IPC/MCP) e salvamento direto em `~/.config/ttyphon/ttyphon.toml`.
- `src/workspace.rs` — Árvore binária de layout de abas e splits (horizontais e verticais) + navegação espacial entre panes.
- `src/renderer/` — `trait Renderer` (`mod.rs`), motor tipográfico nativo (`font.rs` com `cosmic-text`: `fontconfig`, *shaping* HarfBuzz, *hinting*, *fallback* Unicode/Nerd Fonts, emojis coloridos RGBA e HiDPI `scale_factor`), empacotador de Glyph Atlas `RGBA8` (`atlas.rs`), backend **GPU OpenGL 3.3 / GLES 3.0** com *instanced rendering* (`gpu.rs` com `glutin` + `glow`) e backend **CPU** (`cpu.rs` com `softbuffer`) como fallback automático.
- `src/ipc.rs` & `src/mcp.rs` — Socket Unix local opt-in (`0600`) + servidor **Model Context Protocol (MCP)** embutido (`ttyphon --mcp`) expondo `ttyphon_list_panes`, `ttyphon_read_screen`, `ttyphon_read_scrollback`, `ttyphon_last_command` e `ttyphon_send_text`.
- `src/clipboard.rs` — Integração Linux `CLIPBOARD` + `PRIMARY` (`arboard`) e *bracketed paste* (`?2004`).
- `src/config.rs` — Configuração via TOML (`~/.config/ttyphon/ttyphon.toml`) com **hot-reload automático**.
- `src/input.rs` — Tradução de teclado (incluindo *Kitty Keyboard Protocol*) e eventos de mouse `winit` para sequências VT/ANSI e atalhos do terminal.

## Como executar

```bash
cargo run --release            # GPU OpenGL automático (fallback CPU se sem GPU)
cargo run --release -- --cpu   # Força modo CPU (softbuffer)
cargo run --release -- --ipc   # Habilita socket IPC local para MCP / automação
```

### Configuração TOML (com hot-reload ao vivo)
```bash
mkdir -p ~/.config/ttyphon
cargo run -- --print-default-config > ~/.config/ttyphon/ttyphon.toml
```

### Habilitar Shell Integration (`OSC 133` + `OSC 7`)
Adicione ao seu `~/.bashrc`, `~/.zshrc` ou `~/.config/fish/config.fish`:
```bash
# Bash
eval "$(ttyphon --shell-integration bash)"

# Zsh
eval "$(ttyphon --shell-integration zsh)"

# Fish
ttyphon --shell-integration fish | source
```

### Integração com qualquer IA via MCP embutido
Inicie o terminal com `--ipc` (ou `[ipc] enabled = true` no `ttyphon.toml`) e aponte qualquer cliente MCP (Claude, Gemini, Cursor, Zed, etc.) para:
```json
{
  "mcpServers": {
    "ttyphon": {
      "command": "/home/fernando/Projects/ttyphon/target/release/ttyphon",
      "args": ["--mcp"]
    }
  }
}
```
Você também pode testar direto pela linha de comando:
```bash
ttyphon --ipc-call '{"method":"list_panes"}'
ttyphon --ipc-call '{"method":"last_command"}'
```

## Atalhos disponíveis

- **Abas & Splits:** `Ctrl+Shift+T` (nova aba), `Ctrl+Shift+D` (split horizontal), `Ctrl+Shift+E` (split vertical), `Ctrl+Shift+W` (fechar painel), `Ctrl+Tab` / `Ctrl+Shift+Tab` / `Alt+1..9` (abas), `Ctrl+Shift+Setas` (foco entre painéis)
- **Busca & Navegação:** `Ctrl+Shift+F` (busca no scrollback), `Shift+PageUp/PageDown` ou scroll do mouse (histórico), `Ctrl+ + / - / 0` (zoom da fonte)
- **Links & AI:** `Ctrl + Clique` em URLs/`OSC 8` (abre no navegador via `xdg-open`), `Ctrl+Shift+G` (copia o último comando + saída + `exit code` capturados via `OSC 133`)
- **Seleção & Clipboard:** arrastar / duplo clique / triplo clique (`PRIMARY`), `Ctrl+Shift+C` / `Ctrl+Shift+V` / botão do meio, `Shift + mouse` (ignora captura de mouse de apps como `vim`/`htop`)
