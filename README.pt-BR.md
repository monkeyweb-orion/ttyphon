<p align="center">
  <img src="packaging/linux/ttyphon.png" alt="Mascote do ttyphon" width="128" height="128" />
</p>

# ttyphon

[![CI](https://github.com/monkeyweb-orion/ttyphon/actions/workflows/ci.yml/badge.svg)](https://github.com/monkeyweb-orion/ttyphon/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Platform: Linux](https://img.shields.io/badge/Platform-Linux%20(Wayland%20%2F%20X11)-informational.svg)](#instalação)
[![Rust](https://img.shields.io/badge/Built%20with-Rust-orange.svg)](https://www.rust-lang.org/)

> **Read in English:** [README.md](README.md)

Emulador de terminal Linux moderno feito do zero em Rust, com motor próprio (PTY + Grid + Scrollback + Reflow + Protocolos Modernos), abas/splits nativos, transparência configurável, hot-reload de configuração TOML, renderização híbrida (**GPU OpenGL 3.3 / GLES 3.0** com fallback automático para **CPU `softbuffer`**) e servidor **IPC/MCP** embutido para integração agnóstica com qualquer IA.

---

## Destaques

- **Renderização Híbrida GPU + CPU:** Renderizador *instanced* OpenGL 3.3 / GLES 3.0 (`glutin` + `glow`) com fallback automático para `softbuffer` em CPU (ou forçado via `--cpu`).
- **Transparência Real (`0.0..=1.0`):** Seleção explícita de visual transparente no X11/Wayland, *blending* *premultiplied alpha* exato para fontes nítidas sem halo, flag `--opacity`, controle ao vivo nas Preferências e opção `transparent_chrome` para barra de menu/abas translúcida.
- **Motor de Terminal Completo:** PTY Linux/POSIX puro, **reflow automático no resize**, busca no scrollback (`Ctrl+Shift+F`), **grapheme clusters** (acentos combinantes, variation selectors e emojis ZWJ), **ligaduras de programação** via HarfBuzz (`cosmic-text`), estilos/piscar de cursor (`DECSCUSR` / `?12`), sublinhados modernos (`SGR 4:0..5`, `21`, `58`/`59` com *curly* anti-aliased), Synchronized Output (`?2026`), Kitty Keyboard Protocol, IME / *dead keys* com *preedit* inline, hiperlinks (`OSC 8`), clipboard (`OSC 52`) e notificações desktop (`OSC 9`/`777`).
- **Imagens Inline:** Suporte ao **Kitty Graphics Protocol** (`a=q/t/T/p/d`, RGB/RGBA/PNG, compressão zlib e transferências em *chunks*) nos backends GPU e CPU.
- **Produtividade de Workspace:** Abas com renomeação (`Ctrl+Shift+R`) e indicador de atividade, splits redimensionáveis por mouse e teclado (`Ctrl+Alt+Setas`), equalização (`Ctrl+Alt+0`), **Pane Zoom** (`Ctrl+Shift+Z`), herança de diretório (`OSC 7` + `/proc`), navegação entre prompts `OSC 133` (`Ctrl+Shift+PageUp/Down`) com marcadores laterais de status e confirmação ao fechar processo em execução.
- **UX & Multi-Idioma:** **Command Palette** pesquisável (`Ctrl+Shift+P`), painel de **Preferências (`Ctrl+,`)** com preview ao vivo, `[keybindings]` customizáveis no TOML e interface traduzida em **Português (BR), English, Español, Français e Deutsch**.
- **Servidor MCP Embutido para IA:** Socket Unix local opt-in (`0600`) + servidor `ttyphon --mcp` expondo **9 tools** (listar/ler painéis e scrollback, histórico semântico `OSC 133`, aguardar fim de comando, abrir abas/splits e enviar texto com **aprovação interativa na UI**).

---

## Documentação

| Guia | Descrição |
|---|---|
| **[Configuração & Atalhos](docs/configuration.md)** | Referência completa do `ttyphon.toml`, transparência, temas prontos e todas as ações de `[keybindings]` |
| **[Guia de IA & MCP](docs/mcp.md)** | Como configurar no Claude Desktop, Cursor, Zed e Gemini CLI, as 9 tools MCP e o modelo de segurança |
| **[Arquitetura](docs/architecture.md)** | Mapa de módulos, pipeline de renderização e guia para contribuidores |
| **[Changelog](CHANGELOG.md)** | Histórico de versões e novidades |
| **[Segurança](SECURITY.md)** | Modelo de ameaças do IPC/MCP e `OSC 52` e como reportar vulnerabilidades |

---

## Instalação

### Pacotes pré-compilados (GitHub Releases)

Baixe a versão mais recente em [Releases](https://github.com/monkeyweb-orion/ttyphon/releases):

- **Debian / Ubuntu (`.deb`):**
  ```bash
  sudo apt install ./ttyphon_0.2.0_amd64.deb
  ```
- **Fedora / RHEL / openSUSE (`.rpm`):**
  ```bash
  sudo dnf install ./ttyphon-0.2.0-1.*.x86_64.rpm
  ```
- **AppImage universal:**
  ```bash
  chmod +x ttyphon-0.2.0-x86_64.AppImage
  ./ttyphon-0.2.0-x86_64.AppImage
  ```

### Compilar e instalar a partir do código-fonte

Requer Rust (`cargo`, 1.80+) e `ncurses` (`tic` para compilar `ttyphon.terminfo`).

```bash
git clone https://github.com/monkeyweb-orion/ttyphon.git
cd ttyphon

# Instalação local para o usuário (~/.local: binário, ícone, .desktop, terminfo, manpage e completions)
make install-user

# Ou instalação no sistema (/usr/local)
make build
sudo make install
```

Targets de empacotamento inclusos no `Makefile`:

```bash
make deb              # Gera dist/ttyphon_<ver>_<arch>.deb
make tarball          # Gera dist/ttyphon-<ver>-linux-<arch>.tar.gz
make appimage         # Gera dist/ttyphon-<ver>-<arch>.AppImage (requer appimagetool)
make check-packaging  # Valida .desktop, AppStream metainfo e terminfo
```

Receitas para **Fedora/RHEL/openSUSE** (`packaging/rpm/ttyphon.spec`) e **Arch Linux / AUR** (`packaging/arch/PKGBUILD`) também estão incluídas.

---

## Início Rápido

```bash
ttyphon                     # GPU OpenGL automático (fallback CPU se sem GPU)
ttyphon --opacity 0.85      # Inicia com fundo translúcido
ttyphon --cpu               # Força renderizador CPU (softbuffer)
ttyphon --ipc               # Habilita socket IPC local para MCP / automação
ttyphon -d ~/projetos       # Abre o shell em um diretório específico
ttyphon --version           # Exibe a versão instalada
```

### Gerar configuração padrão TOML (com hot-reload)

```bash
mkdir -p ~/.config/ttyphon
ttyphon --print-default-config > ~/.config/ttyphon/ttyphon.toml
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

### Conectar qualquer cliente MCP

Inicie com `ttyphon --ipc` (ou `[ipc] enabled = true` no `ttyphon.toml`) e aponte seu cliente MCP para:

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

Consulte [docs/mcp.md](docs/mcp.md) para detalhes das 9 tools, exemplos com `--ipc-call` e aprovação interativa na UI.

---

## Atalhos Padrão

- **Paleta & Preferências:** `Ctrl+Shift+P` (Command Palette), `Ctrl+,` (Preferências)
- **Abas & Splits:** `Ctrl+Shift+T` (nova aba herdando `CWD`), `Ctrl+Shift+R` (renomear aba), `Ctrl+Shift+D` (split horizontal), `Ctrl+Shift+E` (split vertical), `Ctrl+Shift+W` (fechar painel), `Ctrl+Shift+Z` (Pane Zoom), `Ctrl+Alt+Setas` ou arrastar divisor (redimensionar splits), `Ctrl+Alt+0` ou duplo clique no divisor (equalizar), `Ctrl+Tab` / `Ctrl+Shift+Tab` / `Alt+1..9` (abas), `Ctrl+Shift+Setas` (foco entre painéis)
- **Busca & Navegação:** `Ctrl+Shift+F` (busca no scrollback), `Shift+PageUp/PageDown` (histórico), `Ctrl+Shift+PageUp/PageDown` (saltar entre prompts `OSC 133`), `Ctrl+ + / - / 0` (zoom da fonte)
- **Links, Seleção & IA:** `Ctrl+Clique` em URLs/`OSC 8`, `Ctrl+Shift+G` (copia último comando + saída + `exit code`), `Ctrl+Shift+C` / `Ctrl+Shift+V` / `Shift+Insert`, `Shift+mouse` (ignora captura de mouse de apps como `vim`/`htop`)

---

## Contribuindo & Licença

Contribuições, relatos de bugs e sugestões são muito bem-vindos! Leia [CONTRIBUTING.md](CONTRIBUTING.md) e nosso [Código de Conduta](CODE_OF_CONDUCT.md).

Licenciado sob a [Licença MIT](LICENSE).
