# AI & MCP Server Guide

`ttyphon` ships with an **opt-in local IPC server** and a built-in **Model Context Protocol (MCP)** JSON-RPC 2.0 stdio bridge (`ttyphon --mcp`), allowing any MCP-compatible AI assistant to inspect your terminal panes, read scrollback or structured `OSC 133` command results, manage tabs/splits, and run commands with interactive user approval.

---

## 1. Enable IPC in `ttyphon`

IPC is **disabled by default**. You can enable it in **Preferences (`Ctrl+,`)** (toggle **IPC / MCP Server (AI)**, choose the 3-mode execution policy **Ask in UI / Read-Only / Auto-Allow**, and click **Copy MCP** to copy the ready-to-paste client JSON — or run **Copy MCP Config JSON** from the Command Palette `Ctrl+Shift+P`), per-session via CLI:

```bash
ttyphon --ipc
```

or persistently in `~/.config/ttyphon/ttyphon.toml`:

```toml
[ipc]
enabled = true
allow_execute = false
prompt_on_execute = true
```

When enabled, `ttyphon` creates a user-only Unix domain socket (`0600` permissions) under `$XDG_RUNTIME_DIR/ttyphon/ttyphon-<pid>.sock` (or `/tmp/ttyphon-<uid>/ttyphon-<pid>.sock`) and exports `TTYPHON_SOCKET` to child shells.

For the richest AI experience (`ttyphon_last_command`, `ttyphon_list_commands`, and `ttyphon_wait_command`), also enable [Shell Integration](../README.md#enable-shell-integration-osc-133--osc-7).

---

## 2. Configure Your MCP Client

Point any MCP client (Claude Desktop, Cursor, Zed, Gemini CLI, etc.) to run `ttyphon --mcp`:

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

If you run multiple `ttyphon` windows and want to target a specific one, pass `--socket`:

```json
{
  "mcpServers": {
    "ttyphon": {
      "command": "ttyphon",
      "args": ["--mcp", "--socket", "/run/user/1000/ttyphon/ttyphon-12345.sock"]
    }
  }
}
```

---

## 3. Available MCP Tools (9)

| Tool | Arguments | Description |
|---|---|---|
| `ttyphon_list_panes` | *(none)* | List all open tabs and panes (`pane_id`, tab index, title, `cwd`, grid size, active status) |
| `ttyphon_read_screen` | `pane_id?` | Read the currently visible viewport text from the active or specified pane |
| `ttyphon_read_scrollback` | `pane_id?`, `lines?` | Read the last `N` lines of scrollback + viewport (default: `200`) |
| `ttyphon_last_command` | `pane_id?` | Return the latest semantic `OSC 133` command block (`command`, `output`, `exit_code`, `cwd`) |
| `ttyphon_list_commands` | `pane_id?`, `limit?` | List up to `100` recent `OSC 133` command blocks with exit codes and outputs |
| `ttyphon_send_text` | `text`, `pane_id?`, `execute?` | Type text into a pane. If `execute: true`, appends Enter (`\r`) subject to the security policy below |
| `ttyphon_new_tab` | *(none)* | Open a new tab inheriting the active pane's working directory |
| `ttyphon_split_pane` | `direction?` | Split the active pane (`"horizontal"` or `"vertical"`) |
| `ttyphon_wait_command` | `pane_id?`, `timeout_ms?` | Asynchronously wait for the next `OSC 133;D` command completion event and return its snapshot |

---

## 4. Security & Interactive Approval Model

1. **Opt-in only:** No socket is created unless `--ipc` or `[ipc] enabled = true` is set.
2. **Local user-only socket:** The Unix socket directory and socket file are locked to `0700` / `0600` permissions (accessible only by your OS user; never exposed over TCP/network).
3. **Interactive UI approval for execution:**
   - By default, `allow_execute = false` and `prompt_on_execute = true`.
   - When an AI calls `ttyphon_send_text` with `execute: true`, `ttyphon` displays an in-window modal showing the exact command text and waits for you to press **Allow (`Enter`)** or **Deny (`Esc`)** (or click the buttons).
   - If you set `prompt_on_execute = false` while `allow_execute = false`, `execute: true` calls are rejected outright (read-only / draft-only mode).
   - Only set `allow_execute = true` if you explicitly want unattended command execution from trusted local MCP clients.

---

## 5. Direct CLI Testing (`--ipc-call`)

You can test or script the IPC server directly from any shell without an MCP client:

```bash
ttyphon --ipc-call '{"method":"list_panes"}'
ttyphon --ipc-call '{"method":"last_command"}'
ttyphon --ipc-call '{"method":"list_commands","limit":5}'
ttyphon --ipc-call '{"method":"send_text","text":"cargo test","execute":true}'
```
