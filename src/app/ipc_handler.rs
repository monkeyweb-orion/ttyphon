use std::time::{Duration, Instant};

use serde_json::json;

use super::{App, ConfirmDialogState, ConfirmKind, PendingCommandWaiter};
use crate::ipc::{IncomingIpc, IpcResponse};
use crate::renderer::compute_grid_size;
use crate::workspace::{PaneId, SplitDirection, Workspace};

impl App {
    pub(super) fn handle_ipc_incoming(&mut self, incoming: IncomingIpc) {
        let req = incoming.request;
        let reply_tx = incoming.reply_tx;

        let resolve_pane_id = |requested: Option<u64>, ws: &Workspace| -> Option<PaneId> {
            requested.or_else(|| ws.active_pane_id())
        };

        let resp = match req.method.as_str() {
            "ping" => IpcResponse::ok(json!({
                "name": "ttyphon",
                "version": env!("CARGO_PKG_VERSION"),
                "pid": std::process::id(),
            })),
            "list_panes" => {
                let active_id = self.workspace.active_pane_id();
                let mut list = Vec::new();
                for (tab_idx, tab) in self.workspace.tabs.iter().enumerate() {
                    for pid in tab.pane_ids() {
                        if let Some(pane) = self.workspace.panes.get(&pid) {
                            list.push(json!({
                                "pane_id": pid,
                                "tab_index": tab_idx,
                                "active": Some(pid) == active_id && tab_idx == self.workspace.active_tab,
                                "title": tab.custom_title.as_deref().unwrap_or(&pane.terminal.title),
                                "cwd": pane.terminal.cwd,
                                "cols": pane.terminal.cols(),
                                "rows": pane.terminal.rows(),
                            }));
                        }
                    }
                }
                IpcResponse::ok(json!({ "panes": list }))
            }
            "read_screen" => {
                let Some(pid) = resolve_pane_id(req.pane_id, &self.workspace) else {
                    let _ = reply_tx.send(IpcResponse::err("No active pane"));
                    return;
                };
                let Some(pane) = self.workspace.panes.get(&pid) else {
                    let _ = reply_tx.send(IpcResponse::err(format!("Pane {pid} not found")));
                    return;
                };
                IpcResponse::ok(json!({
                    "pane_id": pid,
                    "cwd": pane.terminal.cwd,
                    "text": pane.terminal.read_screen_text(),
                }))
            }
            "read_scrollback" => {
                let Some(pid) = resolve_pane_id(req.pane_id, &self.workspace) else {
                    let _ = reply_tx.send(IpcResponse::err("No active pane"));
                    return;
                };
                let Some(pane) = self.workspace.panes.get(&pid) else {
                    let _ = reply_tx.send(IpcResponse::err(format!("Pane {pid} not found")));
                    return;
                };
                let lines = req.lines.unwrap_or(200).min(10_000);
                IpcResponse::ok(json!({
                    "pane_id": pid,
                    "cwd": pane.terminal.cwd,
                    "lines": lines,
                    "text": pane.terminal.read_scrollback_text(lines),
                }))
            }
            "last_command" => {
                let Some(pid) = resolve_pane_id(req.pane_id, &self.workspace) else {
                    let _ = reply_tx.send(IpcResponse::err("No active pane"));
                    return;
                };
                let Some(pane) = self.workspace.panes.get(&pid) else {
                    let _ = reply_tx.send(IpcResponse::err(format!("Pane {pid} not found")));
                    return;
                };
                match pane.terminal.last_command_snapshot() {
                    Some(snap) => IpcResponse::ok(json!({
                        "pane_id": pid,
                        "command": snap.command,
                        "output": snap.output,
                        "exit_code": snap.exit_code,
                        "cwd": snap.cwd,
                    })),
                    None => IpcResponse::ok(json!({
                        "pane_id": pid,
                        "command": null,
                        "output": pane.terminal.read_screen_text(),
                        "exit_code": null,
                        "cwd": pane.terminal.cwd,
                        "note": "No OSC 133 command block yet. Enable shell integration with: eval \"$(ttyphon --shell-integration bash)\""
                    })),
                }
            }
            "list_commands" => {
                let Some(pid) = resolve_pane_id(req.pane_id, &self.workspace) else {
                    let _ = reply_tx.send(IpcResponse::err("No active pane"));
                    return;
                };
                let Some(pane) = self.workspace.panes.get(&pid) else {
                    let _ = reply_tx.send(IpcResponse::err(format!("Pane {pid} not found")));
                    return;
                };
                let limit = req.limit.unwrap_or(10).clamp(1, 100);
                let commands: Vec<_> = pane
                    .terminal
                    .list_command_snapshots(limit)
                    .into_iter()
                    .map(|snap| {
                        json!({
                            "command": snap.command,
                            "output": snap.output,
                            "exit_code": snap.exit_code,
                            "cwd": snap.cwd,
                        })
                    })
                    .collect();
                IpcResponse::ok(json!({
                    "pane_id": pid,
                    "count": commands.len(),
                    "commands": commands,
                }))
            }
            "wait_command" => {
                let Some(pid) = resolve_pane_id(req.pane_id, &self.workspace) else {
                    let _ = reply_tx.send(IpcResponse::err("No active pane"));
                    return;
                };
                let Some(pane) = self.workspace.panes.get(&pid) else {
                    let _ = reply_tx.send(IpcResponse::err(format!("Pane {pid} not found")));
                    return;
                };
                let timeout_ms = req.timeout_ms.unwrap_or(30_000).clamp(500, 120_000);
                let initial_completed = pane.terminal.completed_command_count();
                self.pending_waiters.push(PendingCommandWaiter {
                    pane_id: pid,
                    initial_completed,
                    deadline: Instant::now() + Duration::from_millis(timeout_ms),
                    reply_tx,
                });
                return;
            }
            "send_text" => {
                let Some(text) = req.text else {
                    let _ = reply_tx.send(IpcResponse::err("Missing 'text' field"));
                    return;
                };
                let Some(pid) = resolve_pane_id(req.pane_id, &self.workspace) else {
                    let _ = reply_tx.send(IpcResponse::err("No active pane"));
                    return;
                };
                if !self.workspace.panes.contains_key(&pid) {
                    let _ = reply_tx.send(IpcResponse::err(format!("Pane {pid} not found")));
                    return;
                }
                let execute = req.execute.unwrap_or(false);
                if execute && !self.config.ipc.allow_execute {
                    if self.config.ipc.prompt_on_execute {
                        if self.confirm_dialog.is_some() {
                            let _ = reply_tx.send(IpcResponse::err(
                                "Another confirmation dialog is already open in ttyphon",
                            ));
                            return;
                        }
                        self.menu.close_popups();
                        self.palette_cmd.close();
                        self.confirm_dialog = Some(ConfirmDialogState {
                            kind: ConfirmKind::McpExecute {
                                pane_id: pid,
                                command: text,
                                reply_tx,
                            },
                            allow_hovered: false,
                            deny_hovered: false,
                        });
                        self.update_cursor_icon();
                        self.request_redraw();
                        return;
                    }
                    let _ = reply_tx.send(IpcResponse::err(
                        "Remote execution disabled. Set [ipc] allow_execute = true or prompt_on_execute = true in ttyphon.toml.",
                    ));
                    return;
                }
                let Some(pane) = self.workspace.panes.get_mut(&pid) else {
                    let _ = reply_tx.send(IpcResponse::err(format!("Pane {pid} not found")));
                    return;
                };
                let payload = if execute {
                    let mut s = text;
                    if !s.ends_with('\r') && !s.ends_with('\n') {
                        s.push('\r');
                    }
                    s.replace('\n', "\r")
                } else {
                    text.chars()
                        .map(|c| match c {
                            '\r' | '\n' => ' ',
                            _ => c,
                        })
                        .filter(|&c| !c.is_control() || c == '\t')
                        .collect()
                };
                if let Err(err) = pane.pty.write_all(payload.as_bytes()) {
                    let _ =
                        reply_tx.send(IpcResponse::err(format!("Failed writing to PTY: {err}")));
                    return;
                }
                self.request_redraw();
                IpcResponse::ok(json!({ "pane_id": pid, "executed": execute }))
            }
            "new_tab" => {
                let bounds = self.workspace_bounds();
                let (cell_w, cell_h) = self
                    .renderer
                    .as_ref()
                    .map(|r| r.cell_size())
                    .unwrap_or((8, 16));
                let (pad_x, pad_y) = self
                    .renderer
                    .as_ref()
                    .map(|r| r.padding())
                    .unwrap_or((8, 8));
                let (cols, rows) =
                    compute_grid_size(bounds.w, bounds.h, cell_w, cell_h, pad_x, pad_y);
                let cwd = self.active_pane_cwd();
                match self.spawn_pane(cols, rows, cwd.as_deref()) {
                    Ok(pane) => {
                        let pid = pane.id;
                        self.workspace.add_tab(pane);
                        self.sync_all_panes_to_layout();
                        self.update_window_title();
                        self.request_redraw();
                        IpcResponse::ok(json!({ "pane_id": pid }))
                    }
                    Err(err) => IpcResponse::err(err),
                }
            }
            "split_pane" => {
                let dir = match req.direction.as_deref().unwrap_or("horizontal") {
                    "vertical" | "v" => SplitDirection::Vertical,
                    _ => SplitDirection::Horizontal,
                };
                let cwd = self.active_pane_cwd();
                match self.spawn_pane(80, 24, cwd.as_deref()) {
                    Ok(pane) => {
                        let pid = pane.id;
                        if self.workspace.split_active_pane(pane, dir) {
                            self.sync_all_panes_to_layout();
                            self.update_window_title();
                            self.request_redraw();
                            IpcResponse::ok(json!({ "pane_id": pid }))
                        } else {
                            IpcResponse::err("Failed to split active pane")
                        }
                    }
                    Err(err) => IpcResponse::err(err),
                }
            }
            "notify" => {
                let title = req.title.unwrap_or_else(|| "ttyphon".to_string());
                let body = req.body.unwrap_or_default();
                self.emit_desktop_notification(&title, &body);
                IpcResponse::ok(json!({ "notified": true }))
            }
            other => IpcResponse::err(format!("Unknown IPC method: {other}")),
        };

        let _ = reply_tx.send(resp);
    }
}
