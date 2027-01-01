//! The conversations in the desktop's launcher (`hey-computer-menus`).
//!
//! The launcher is wayland-shell. It starts this program when a menu opens, shows the rows that
//! come on its standard output and writes on its standard input what the user does (`shell`). Rows
//! come from the daemon (`daemon`), and what the configuration decides is in a settings file
//! (`settings`). `list` is a page of rows with actions for each. `tools` starts programs, copies
//! and notifies, `subject` is the block above the actions of a submenu, `text` how times and lists
//! are written.
//!
//! - **Asking is not here.** A reply opens the field of `hey-computer-overlay`. That shares `daemon`,
//!   `settings`, and `context`, which knows the files that a question is about.
//! - **The window comes first.** A menu sends its page at once, with `busy`, and asks the daemon
//!   then. What is on the page stays there when a request fails, with the error above it.
//! - **What is typed early stays.** Until the program has said something, the window shows the page
//!   that `nix/menus.nix` registers. It has to be the first page of the program: the shell empties
//!   the field for one with another id, or for a `query`.
//! - **Nothing is done twice.** After a change the list is asked again and replaced by `set`; a
//!   note says that it worked, only if the daemon said so.
//!
//! The server is built without this module, and its sources are not among those of the server
//! package (`flake.nix`), so a change here deploys nothing.
//!
//! Tests run only below `scripts/menus-isolated.sh`, see `test`.

pub mod context;
pub mod daemon;
pub mod history;
pub mod list;
pub mod settings;
pub mod shell;
pub mod subject;
#[cfg(test)]
pub mod test;
pub mod text;
pub mod tools;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::Parser;

use self::daemon::Daemon;
use self::settings::Settings;
use self::shell::{FromShell, Shell, View};
use self::tools::Tools;
use crate::config::Config;

/// The conversations of Hey Computer for wayland-shell, which starts this program.
#[derive(Parser)]
#[command(name = "hey-computer-menus")]
struct Args {
    /// What the Home Manager module decided (JSON).
    #[arg(long, value_name = "FILE")]
    settings: Option<PathBuf>,
}

/// The whole program, called by `src/bin/hey-computer-menus.rs`.
pub fn main() -> ExitCode {
    let args = Args::parse();
    crate::cli::init_tracing(0);
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("hey-computer-menus: {error}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(serve(args));
    // Reading standard input never ends by itself.
    runtime.shutdown_background();
    ExitCode::SUCCESS
}

async fn serve(args: Args) {
    let mut shell = Shell::new(
        tokio::io::BufReader::new(tokio::io::stdin()),
        tokio::io::stdout(),
    );
    match tools(&args) {
        Ok(tools) => {
            history::run(&tools, &mut shell).await;
            shell.close();
            shell.finish().await;
            tools.settle().await;
        }
        Err(error) => {
            // Without a page the window would only vanish.
            shell.view(View::list(history::HOME, ""));
            shell.done();
            shell.error(format!("{error:#}"));
            while let Some(event) = shell.next().await {
                if let FromShell::Back(_) = event {
                    break;
                }
            }
        }
    }
}

fn tools(args: &Args) -> anyhow::Result<Tools> {
    let settings = match &args.settings {
        Some(path) => Settings::load(path)?,
        None => Settings::default(),
    };
    let config = Arc::new(Config::load(settings.config.as_deref())?);
    let daemon = Daemon::new(config.clone());
    Ok(Tools::new(settings, config, daemon))
}
