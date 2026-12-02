use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use serde_json::{json, Value};

use crate::ipc::{discover_active_socket, send_ipc_request, IpcRequest};

/// Runs a built-in Model Context Protocol (MCP) JSON-RPC 2.0 server over stdio (`ttyphon --mcp`).
/// Any MCP-compatible AI client (Claude, Gemini, Cursor, Zed, etc.) can attach directly to a
/// running `ttyphon` terminal (started with `--ipc` or `[ipc] enabled = true`).
pub fn run_mcp_stdio(explicit_socket: Option<PathBuf>) -> i32 {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let resp = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("Parse error: {err}") }
                });
                let _ = writeln!(out, "{resp}");
                let _ = out.flush();
                continue;
            }
        };

        if let Some(resp) = handle_mcp_message(&req, explicit_socket.as_ref()) {
            let _ = writeln!(out, "{resp}");
            let _ = out.flush();
        }
    }
    0
}

pub fn handle_mcp_message(req: &Value, explicit_socket: Option<&PathBuf>) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");

    // Notifications (no id) require no response
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let id = id.unwrap();

    match method {
        "initialize" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "ttyphon",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        })),
        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": mcp_tool_definitions()
            }
        })),
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or(Value::Null);
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));

            let result = dispatch_tool(name, &args, explicit_socket);
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": result
            }))
        }
        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("Method not found: {method}")
            }
        })),
    }
}

fn empty_req(method: &str) -> IpcRequest {
    IpcRequest {
        method: method.to_string(),
        pane_id: None,
        text: None,
        lines: None,
        execute: None,
        direction: None,
        title: None,
        body: None,
        limit: None,
        timeout_ms: None,
    }
}

fn dispatch_tool(name: &str, args: &Value, explicit_socket: Option<&PathBuf>) -> Value {
    let ipc_req = match name {
        "ttyphon_list_panes" => empty_req("list_panes"),
        "ttyphon_read_screen" => {
            let mut r = empty_req("read_screen");
            r.pane_id = args.get("pane_id").and_then(|v| v.as_u64());
            r
        }
        "ttyphon_read_scrollback" => {
            let mut r = empty_req("read_scrollback");
            r.pane_id = args.get("pane_id").and_then(|v| v.as_u64());
            r.lines = args
                .get("lines")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize);
            r
        }
        "ttyphon_last_command" => {
            let mut r = empty_req("last_command");
            r.pane_id = args.get("pane_id").and_then(|v| v.as_u64());
            r
        }
        "ttyphon_list_commands" => {
            let mut r = empty_req("list_commands");
            r.pane_id = args.get("pane_id").and_then(|v| v.as_u64());
            r.limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize);
            r
        }
        "ttyphon_send_text" => {
            let mut r = empty_req("send_text");
            r.pane_id = args.get("pane_id").and_then(|v| v.as_u64());
            r.text = args
                .get("text")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            r.execute = args.get("execute").and_then(|v| v.as_bool());
            r
        }
        "ttyphon_new_tab" => empty_req("new_tab"),
        "ttyphon_split_pane" => {
            let mut r = empty_req("split_pane");
            r.direction = args
                .get("direction")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            r
        }
        "ttyphon_wait_command" => {
            let mut r = empty_req("wait_command");
            r.pane_id = args.get("pane_id").and_then(|v| v.as_u64());
            r.timeout_ms = args.get("timeout_ms").and_then(|v| v.as_u64());
            r
        }
        _ => {
            return json!({
                "content": [{ "type": "text", "text": format!("Unknown tool: {name}") }],
                "isError": true
            });
        }
    };

    let sock = explicit_socket.cloned().or_else(discover_active_socket);
    let Some(sock) = sock else {
        return json!({
            "content": [{
                "type": "text",
                "text": "No running ttyphon IPC socket found. Start ttyphon with `--ipc` or `[ipc] enabled = true` in ttyphon.toml."
            }],
            "isError": true
        });
    };

    match send_ipc_request(&sock, &ipc_req) {
        Ok(resp) if resp.ok => {
            let pretty = serde_json::to_string_pretty(&resp.result.unwrap_or(Value::Null))
                .unwrap_or_default();
            json!({
                "content": [{ "type": "text", "text": pretty }],
                "isError": false
            })
        }
        Ok(resp) => json!({
            "content": [{
                "type": "text",
                "text": resp.error.unwrap_or_else(|| "IPC call failed".to_string())
            }],
            "isError": true
        }),
        Err(err) => json!({
            "content": [{ "type": "text", "text": err }],
            "isError": true
        }),
    }
}

fn mcp_tool_definitions() -> Value {
    json!([
        {
            "name": "ttyphon_list_panes",
            "description": "List all open tabs and panes in the running ttyphon terminal (pane_id, tab, title, cwd, size, active).",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        },
        {
            "name": "ttyphon_read_screen",
            "description": "Read the current visible terminal viewport text from the active (or specified) pane.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane_id": { "type": "integer", "description": "Optional pane ID (defaults to active pane)" }
                }
            }
        },
        {
            "name": "ttyphon_read_scrollback",
            "description": "Read the last N lines of scrollback history plus viewport from a ttyphon pane.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane_id": { "type": "integer", "description": "Optional pane ID (defaults to active pane)" },
                    "lines": { "type": "integer", "description": "Number of lines to read (default: 200)" }
                }
            }
        },
        {
            "name": "ttyphon_last_command",
            "description": "Retrieve the most recent semantic command block (command, output, exit_code, cwd) captured via OSC 133 shell integration.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane_id": { "type": "integer", "description": "Optional pane ID (defaults to active pane)" }
                }
            }
        },
        {
            "name": "ttyphon_list_commands",
            "description": "List the last N semantic command blocks (command, output, exit_code, cwd) captured via OSC 133 shell integration.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane_id": { "type": "integer", "description": "Optional pane ID (defaults to active pane)" },
                    "limit": { "type": "integer", "description": "Maximum number of recent commands to return (default: 10, max: 100)" }
                }
            }
        },
        {
            "name": "ttyphon_send_text",
            "description": "Insert text into the terminal pane prompt. When execute=true, either executes directly if [ipc] allow_execute = true, or prompts the user interactively inside ttyphon UI for one-time approval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane_id": { "type": "integer", "description": "Optional pane ID (defaults to active pane)" },
                    "text": { "type": "string", "description": "Text or command to send to the pane" },
                    "execute": { "type": "boolean", "description": "Whether to press Enter after inserting text (default: false)" }
                },
                "required": ["text"]
            }
        },
        {
            "name": "ttyphon_new_tab",
            "description": "Open a new terminal tab in ttyphon (inheriting the active pane's working directory).",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        },
        {
            "name": "ttyphon_split_pane",
            "description": "Split the active terminal pane horizontally (side-by-side) or vertically (stacked).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "direction": { "type": "string", "enum": ["horizontal", "vertical"], "description": "Split direction (default: horizontal)" }
                }
            }
        },
        {
            "name": "ttyphon_wait_command",
            "description": "Wait until the next OSC 133;D command completion event on the pane and return its command snapshot (command, output, exit_code, cwd).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane_id": { "type": "integer", "description": "Optional pane ID (defaults to active pane)" },
                    "timeout_ms": { "type": "integer", "description": "Timeout in milliseconds (default: 30000, max: 120000)" }
                }
            }
        }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_initialize_and_tools_list() {
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
        let resp = handle_mcp_message(&init, None).expect("init reply");
        assert_eq!(resp["result"]["serverInfo"]["name"], "ttyphon");

        let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
        let resp = handle_mcp_message(&list, None).expect("tools/list reply");
        let tools = resp["result"]["tools"].as_array().expect("tools array");
        assert_eq!(tools.len(), 9);
        assert!(tools.iter().any(|t| t["name"] == "ttyphon_last_command"));
        assert!(tools.iter().any(|t| t["name"] == "ttyphon_list_commands"));
        assert!(tools.iter().any(|t| t["name"] == "ttyphon_wait_command"));
        assert!(tools.iter().any(|t| t["name"] == "ttyphon_new_tab"));
        assert!(tools.iter().any(|t| t["name"] == "ttyphon_split_pane"));
    }
}
