# ttyphon

Emulador de terminal Linux completo feito do zero em Rust, com motor próprio (PTY + Grid + Scrollback + Alternate Screen + Seleção + Mouse Tracking + Busca + Protocolos Modernos), abas/splits nativos, hot-reload de configuração TOML, renderização híbrida (**GPU OpenGL 3.3 / GLES 3.0** com fallback automático para **CPU `softbuffer`**) e servidor **IPC/MCP** embutido para integração agnóstica com qualquer IA.

## Arquitetura

- `src/main.rs`, `src/cli.rs` & `src/app/` — Entrypoint, parsing de argumentos CLI, loop de eventos `winit` (`events.rs`), ciclo de vida/blink/IME (`mod.rs`) e dispatcher IPC (`ipc_handler.rs`).
- `src/pty.rs` — PTY Linux/POSIX puro (`posix_openpt`, `grantpt`, `unlockpt`, `ptsname_r`, `fork`, `setsid`, `TIOCSCTTY`, `TIOCSWINSZ` / `SIGWINCH`, exporta `TERM_PROGRAM=ttyphon` e `TTYPHON_SOCKET`).
- `src/terminal/` — Estado do terminal (`cell.rs`, `grid.rs`, `parser.rs`, `graphics.rs`, `palette.rs`, `selection.rs`, `mod.rs`):
  - Grid de células com **reflow automático no resize** (*soft-wrap* preservado no scrollback e na cópia), **grapheme clusters** (acentos combinantes, variation selectors e emojis ZWJ), cores ANSI 16 / 256 / TrueColor RGB, scrollback configurável, busca *case-insensitive*, *alternate screen buffer*, margens de scroll, seleção por caractere/palavra/linha e *mouse tracking* (`?9`/`?1000`/`?1002`/`?1003`/`?1006` SGR).
  - **Protocolos modernos:** Synchronized Output (`?2026h`/`l`), **Kitty Graphics Protocol** (imagens inline RGB/RGBA/PNG com compressão zlib e transferência em chunks nos backends GPU e CPU), **estilos de cursor (`DECSCUSR` / `?12`)** com piscar configurável (`block`/`bar`/`underline`), **sublinhados modernos (`SGR 4:0..5`, `21`, `58`/`59` — *single*, *double*, *curly*, *dotted*, *dashed* com cor independente)**, **Kitty Keyboard Protocol** (`CSI > / < / ? / = u`), hiperlinks (`OSC 8` + detecção implícita de URLs), **Shell Integration semântica (`OSC 133` — blocos de comando/saída/exit code + marcadores laterais)**, rastreamento de diretório (`OSC 7` + `/proc/<pid>/cwd`), clipboard (`OSC 52`) e notificações desktop (`OSC 9` / `OSC 777`).
- `src/i18n.rs` — Suporte multi-idioma (**`pt-BR`**, **`en-US`**, **`es-ES`**, **`fr-FR`**, **`de-DE`**) com detecção automática do locale do sistema (`LC_ALL`/`LANG`), flag `--lang` e troca ao vivo nas Preferências.
- `src/menu.rs`, `src/palette_cmd.rs` & `src/preferences.rs` — Menu próprio, **Command Palette (`Ctrl+Shift+P`)** pesquisável com troca rápida de temas/ações, renomeação de abas (`Ctrl+Shift+R`), confirmação interativa ao fechar processo ativo ou aprovar execução MCP, e painel de **Preferências (`Ctrl+,`)** com preview ao vivo (idioma, temas, opacidade, fontes instaladas no sistema, tamanho, padding, scrollback, estilo/piscar do cursor, renderizador, `OSC 52`, IPC/MCP) e salvamento direto em `~/.config/ttyphon/ttyphon.toml`.
- `src/workspace.rs` — Árvore binária de layout de abas e splits (horizontais e verticais), arraste/redimensionamento de divisores, Pane Zoom (`Ctrl+Shift+Z`), indicador de atividade em abas inativas e navegação espacial entre panes.
- `src/renderer/` — `trait Renderer` (`mod.rs`), motor tipográfico nativo (`font.rs` com `cosmic-text`: `fontconfig`, *shaping* HarfBuzz com **ligaduras de programação** e *grapheme clusters*, *hinting*, *fallback* Unicode/Nerd Fonts, emojis coloridos RGBA e HiDPI `scale_factor`), empacotador de Glyph Atlas `RGBA8` (`atlas.rs`, incluindo sprite procedural anti-aliased para sublinhado *curly*), backend **GPU OpenGL 3.3 / GLES 3.0** com transparência alfa, texturas de imagens inline e *instanced rendering* (`gpu.rs` com `glutin` + `glow`) e backend **CPU** (`cpu.rs` com `softbuffer`) como fallback automático.
- `src/ipc.rs` & `src/mcp.rs` — Socket Unix local opt-in (`0600`) + servidor **Model Context Protocol (MCP)** embutido (`ttyphon --mcp`) expondo `ttyphon_list_panes`, `ttyphon_read_screen`, `ttyphon_read_scrollback`, `ttyphon_last_command`, `ttyphon_list_commands`, `ttyphon_send_text` (com aprovação interativa na UI), `ttyphon_new_tab`, `ttyphon_split_pane` e `ttyphon_wait_command`.
- `src/clipboard.rs` — Integração Linux `CLIPBOARD` + `PRIMARY` (`arboard`) e *bracketed paste* (`?2004`).
- `src/config.rs` — Configuração via TOML (`~/.config/ttyphon/ttyphon.toml`) com **hot-reload automático** e seção `[keybindings]` customizável.
- `src/input.rs` — `KeyMap` configurável via TOML + tradução de teclado (incluindo *Kitty Keyboard Protocol* e suporte a **IME / dead keys** com *preedit* inline) e eventos de mouse `winit` para sequências VT/ANSI e atalhos do terminal.

## Como executar

```bash
cargo run --release            # GPU OpenGL automático (fallback CPU se sem GPU)
cargo run --release -- --cpu   # Força modo CPU (softbuffer)
cargo run --release -- --ipc   # Habilita socket IPC local para MCP / automação
```

## Instalação & Empacotamento Linux

O projeto inclui `Makefile` padrão (`PREFIX`/`DESTDIR`), assets FreeDesktop (ícone SVG, `.desktop`, AppStream `metainfo.xml`, `terminfo`, manpage `ttyphon(1)` e *completions* para `bash`/`zsh`/`fish`) e receitas prontas para as principais distribuições:

```bash
# Instalação local para o usuário (~/.local) — binário, ícone, .desktop, terminfo, manpage e completions
make install-user

# Instalação no sistema (/usr/local)
make build
sudo make install

# Gerar pacote Debian/Ubuntu (.deb) em dist/
make deb
sudo apt install ./dist/ttyphon_0.2.0_amd64.deb

# Gerar tarball de distribuição ou AppImage em dist/
make tarball
make appimage

# Validar .desktop, AppStream metainfo e terminfo
make check-packaging
```

- **Fedora / RHEL / openSUSE:** receita RPM em [`packaging/rpm/ttyphon.spec`](packaging/rpm/ttyphon.spec) (`rpmbuild -bb packaging/rpm/ttyphon.spec`).
- **Arch Linux / AUR:** receita em [`packaging/arch/PKGBUILD`](packaging/arch/PKGBUILD) (`makepkg -si`).
- **CI & Releases automáticos:** workflows em `.github/workflows/ci.yml` (testes, clippy, validação de empacotamento) e `.github/workflows/release.yml` (publicação de `.deb`, `.rpm`, `.AppImage`, `.tar.gz` e `SHA256SUMS` ao enviar tags `v*`).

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

- **Abas & Splits:** `Ctrl+Shift+T` (nova aba herdando `CWD`), `Ctrl+Shift+R` (renomear aba), `Ctrl+Shift+D` (split horizontal), `Ctrl+Shift+E` (split vertical), `Ctrl+Shift+W` (fechar painel com confirmação se houver processo ativo), `Ctrl+Shift+Z` (maximizar/restaurar painel — *Pane Zoom*), `Ctrl+Alt+Setas` ou arrastar divisor (redimensionar splits), `Ctrl+Alt+0` ou duplo clique no divisor (equalizar 50/50), `Ctrl+Tab` / `Ctrl+Shift+Tab` / `Alt+1..9` (abas), `Ctrl+Shift+Setas` (foco entre painéis)
- **Paleta, Busca & Navegação:** `Ctrl+Shift+P` (Command Palette), `Ctrl+Shift+F` (busca no scrollback), `Shift+PageUp/PageDown` ou scroll do mouse (histórico), `Ctrl+Shift+PageUp/PageDown` (saltar entre prompts `OSC 133`), `Ctrl+ + / - / 0` (zoom da fonte), `Ctrl+,` (Preferências)
- **Links & AI:** `Ctrl + Clique` em URLs/`OSC 8` (abre no navegador via `xdg-open`), `Ctrl+Shift+G` (copia o último comando + saída + `exit code` capturados via `OSC 133`)
- **Seleção & Clipboard:** arrastar / duplo clique / triplo clique (`PRIMARY`), `Ctrl+Shift+C` / `Ctrl+Shift+V` / botão do meio, `Shift + mouse` (ignora captura de mouse de apps como `vim`/`htop`)
