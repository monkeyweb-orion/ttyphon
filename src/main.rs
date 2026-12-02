mod app;
mod cli;
mod clipboard;
mod config;
mod i18n;
mod input;
mod ipc;
mod mcp;
mod menu;
mod palette_cmd;
mod preferences;
mod pty;
mod renderer;
mod terminal;
mod workspace;

use winit::event_loop::{ControlFlow, EventLoop};

use crate::app::{App, AppEvent};
use crate::cli::CliOverrides;

fn main() {
    let cli = CliOverrides::from_args();
    let (config, config_path) = cli.load_config();

    let event_loop = EventLoop::<AppEvent>::with_user_event()
        .build()
        .expect("Failed to create winit event loop");
    event_loop.set_control_flow(ControlFlow::Wait);

    let proxy = event_loop.create_proxy();
    let mut app = App::new(cli, config, config_path, proxy);
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("Event loop error: {err}");
    }
}
