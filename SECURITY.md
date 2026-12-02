# Security Policy

## Supported Versions

Security fixes are applied to the latest release on the `main` branch.

| Version | Supported |
|---|---|
| `0.2.x` | Yes |
| `< 0.2.0` | No |

## Security Architecture & Threat Model

Because `ttyphon` is a terminal emulator with optional AI/MCP integration, it enforces several security boundaries by design:

1. **Opt-in local IPC (`0600`):** The Unix domain socket is **disabled by default** and never bound to a TCP port. When enabled (`--ipc` or `[ipc] enabled = true`), its directory (`0700`) and socket file (`0600`) are restricted to the current OS user.
2. **Interactive execution approval:** By default (`allow_execute = false`, `prompt_on_execute = true`), external MCP/IPC calls requesting command execution (`execute: true`) require explicit confirmation inside the `ttyphon` window before `\r` is sent to the PTY.
3. **Hyperlink scheme filtering (`OSC 8`):** Only `http://` and `https://` URLs are accepted for hyperlink activation; dangerous schemes such as `file://` or custom handlers are rejected.
4. **Clipboard (`OSC 52`):** Write-only clipboard support is configurable via `[terminal] allow_osc52` and can be disabled live in Preferences (`Ctrl+,`) or `ttyphon.toml`.
5. **Bounded IPC & graphics payloads:** IPC frames, scrollback buffers, and Kitty Graphics image buffers enforce strict size limits to prevent memory exhaustion from untrusted terminal output.

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues.**

Instead, please use GitHub's private **Security Advisories** feature on this repository:

- Navigate to the **Security** tab → **Advisories** → **Report a vulnerability**.

Please include:
- A clear description of the vulnerability and potential impact
- Steps to reproduce or a minimal proof-of-concept escape sequence / IPC payload
- Affected `ttyphon --version` and environment details (distro, Wayland/X11, renderer backend)

We aim to acknowledge reports within 72 hours and coordinate a fix and disclosure timeline with you.
