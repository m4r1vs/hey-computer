//! `hey-computer-overlay`: where you ask Computer on Linux. A resident program of the session with one
//! layer over the focused monitor.
//!
//! - `feed` hears the key and the voice from `npu-dictate`. While the key is held there is only a drop with
//!   Computer's face, and clicks go through.
//! - `door` takes `hey-computer-overlay ask` of other programs.
//! - `flow` decides what happens, and is the only part with a state.
//! - `stage` is the window, `field` and `answer` are in it, and `edge` is the shape of the drop. The
//!   answer is drawn by the app's own code in `viewer`.
//!
//! Nothing runs while nothing is seen: the window is not mapped, and the threads wait for a line.

mod answer;
mod door;
mod edge;
mod feed;
mod field;
mod flow;
mod sounds;
mod stage;

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use gtk4::{gdk, gio, prelude::*};
use wayland_shell_daemon::theme;

use crate::config::Config;
use crate::menus::settings::Settings;

#[derive(Parser)]
#[command(name = "hey-computer-overlay", version)]
struct Cli {
    /// Configuration of hey-computer, else the user's own.
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,
    /// The programs that this one uses, as JSON.
    #[arg(long, value_name = "FILE")]
    settings: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open the field, or close it if it is open and nothing is said about the question.
    Ask(door::Ask),
}

/// Without a command it is the service.
pub fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    crate::cli::init_tracing(0);
    if let Some(Command::Ask(ask)) = cli.command {
        return door::ask(ask);
    }
    end_on_panic();
    let mut settings = match &cli.settings {
        Some(path) => Settings::load(path)?,
        None => Settings::default(),
    };
    if let Some(config) = cli.config {
        settings.config = Some(config);
    }
    let config = Arc::new(Config::load(settings.config.as_deref())?);
    let (tell, callers) = tokio::sync::mpsc::unbounded_channel();
    door::open(tell)?;

    gtk4::init().context("there is no display")?;
    if let Some(settings) = gtk4::Settings::default() {
        // Else an answer comes with its first paragraph selected
        settings.set_gtk_label_select_on_focus(false);
    }
    let display = gdk::Display::default().context("there is no display")?;
    let _theme = theme::install(&display);
    let app = gtk4::Application::builder()
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    // No window is open most of the time
    let _hold = app.hold();
    let start = RefCell::new(Some((config, settings, callers)));
    let flow = RefCell::new(None);
    app.connect_activate(move |app| {
        let Some((config, settings, callers)) = start.take() else {
            return;
        };
        match flow::Flow::start(app, config, settings, callers) {
            Ok(started) => {
                flow.replace(Some(started));
            }
            Err(error) => {
                tracing::error!("{error:#}");
                std::process::exit(1);
            }
        }
    });
    app.run_with_args::<&str>(&[]);
    Ok(ExitCode::SUCCESS)
}

/// GTK goes on after a panic in a callback, with half of a state. Started again it is whole.
fn end_on_panic() {
    let tell = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        tell(panic);
        std::process::exit(101);
    }));
}
