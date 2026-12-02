# Contributing to ttyphon

Thank you for your interest in contributing to `ttyphon`! Bug reports, documentation improvements, translations, packaging fixes, and code pull requests are all welcome.

## Development Setup

### Prerequisites (Linux)

- **Rust toolchain:** 1.80+ (`rustup` with `rustfmt` and `clippy`)
- **System tools for packaging checks:** `ncurses` (`tic`), `desktop-file-utils`, `appstream` (optional for local runs, required for `make check-packaging`)
- **Runtime libraries:** `fontconfig`, plus Wayland and/or X11 + OpenGL drivers (or test with `--cpu` in headless/VM environments)

```bash
git clone https://github.com/monkeyweb-orion/ttyphon.git
cd ttyphon
cargo run
```

## Quality Checks (Required for CI)

Before opening a pull request, please verify that all checks pass locally:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
make check-packaging
```

If you modify rendering, keyboard input, or UI overlays:
- Verify parity across **both** backends: `cargo run` (GPU) and `cargo run -- --cpu` (CPU `softbuffer`).
- Keep UI strings localized across all 5 locales in `src/i18n.rs` (`en-US`, `pt-BR`, `es-ES`, `fr-FR`, `de-DE`).
- Add unit tests for new terminal parser sequences, grid/reflow behavior, config parsing, keybindings, or MCP handlers.

## Pull Request Guidelines

1. Keep PRs focused on a single feature, bug fix, or refactor.
2. Follow the repository's [Architecture Overview](docs/architecture.md) and existing code style.
3. Update documentation (`README.md`, `docs/`, `CHANGELOG.md`, manpage, or shell completions) when adding CLI flags, config options, shortcuts, or MCP tools.
4. Explain how you tested the change (Wayland/X11, GPU/CPU, unit tests) in the PR description.

## Reporting Bugs

Please open a [Bug Report](https://github.com/monkeyweb-orion/ttyphon/issues/new/choose) including:
- `ttyphon --version`
- Linux distribution, desktop environment/compositor (Wayland or X11), and renderer backend (`GPU` vs `CPU`)
- Minimal steps to reproduce (or exact escape sequence / command output)

## Community

All contributors are expected to follow our [Code of Conduct](CODE_OF_CONDUCT.md).
