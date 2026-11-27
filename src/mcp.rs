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
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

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

fn dispatch_tool(name: &str, args: &Value, explicit_socket: Option<&PathBuf>) -> Value {
    let ipc_req = match name {
        "ttyphon_list_panes" => IpcRequest {
            method: "list_panes".to_string(),
            pane_id: None,
            text: None,
            lines: None,
            execute: None,
            direction: None,
            title: None,
            body: None,
        },
        "ttyphon_read_screen" => IpcRequest {
            method: "read_screen".to_string(),
            pane_id: args.get("pane_id").and_then(|v| v.as_u64()),
            text: None,
            lines: None,
            execute: None,
            direction: None,
            title: None,
            body: None,
        },
        "ttyphon_read_scrollback" => IpcRequest {
            method: "read_scrollback".to_string(),
            pane_id: args.get("pane_id").and_then(|v| v.as_u64()),
            text: None,
            lines: args
                .get("lines")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize),
            execute: None,
            direction: None,
            title: None,
            body: None,
        },
        "ttyphon_last_command" => IpcRequest {
            method: "last_command".to_string(),
            pane_id: args.get("pane_id").and_then(|v| v.as_u64()),
            text: None,
            lines: None,
            execute: None,
            direction: None,
            title: None,
            body: None,
        },
        "ttyphon_send_text" => IpcRequest {
            method: "send_text".to_string(),
            pane_id: args.get("pane_id").and_then(|v| v.as_u64()),
            text: args.get("text").and_then(|v| v.as_str()).map(str::to_string),
            lines: None,
            execute: args.get("execute").and_then(|v| v.as_bool()),
            direction: None,
            title: None,
            body: None,
        },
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
            "name": "ttyphon_send_text",
            "description": "Insert text into the terminal pane prompt for the user to review. Setting execute=true only sends Enter if [ipc] allow_execute = true in ttyphon.toml.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pane_id": { "type": "integer", "description": "Optional pane ID (defaults to active pane)" },
                    "text": { "type": "string", "description": "Text to insert into the terminal" },
                    "execute": { "type": "boolean", "description": "If true and allowed by user config, appends Enter to run the command" }
                },
                "required": ["text"]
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
        let resp = handle_mcp_message(&init, None).expect("init response");
        assert_eq!(resp["result"]["serverInfo"]["name"], "ttyphon");

        let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
        let list_resp = handle_mcp_message(&list, None).expect("tools/list response");
        let tools = list_resp["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 5);
        assert_eq!(tools[3]["name"], "ttyphon_last_command");
    }
}
