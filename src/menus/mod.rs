//! The menus of Hey Computer in the desktop's launcher (`hey-computer-menus`): asking,
//! conversations, projects, schedules and coding sessions.
//!
//! The launcher is wayland-shell. It starts this program when a menu opens, shows the rows that
//! come on its standard output and writes on its standard input what the user does (`shell`). Rows
//! come from the daemon (`daemon`), and what the configuration decides is in a settings file
//! (`settings`). `tools` starts programs, copies and notifies, `subject` is the block above the
//! actions of a submenu, `text` how times and lists are written.
//!
//! - **One program for all menus.** Conversations and projects lead to `ask`, so the menus are
//!   pages of one window that open each other with [`open`] and return with [`End::Back`].
//! - **The window comes first.** A menu sends its page at once, with `busy`, and asks the daemon
//!   then. What is on the page stays there when a request fails, with the error above it.
//! - **Nothing is done twice.** After a change the list is asked again and replaced by `set`; a
//!   note says that it worked, only if the daemon said so.
//! - A menu that is not built yet has `READY = false`. The Home Manager module reads that line
//!   and does not register it, so that whatever opened the menu before still does.
//!
//! The server is built without this module, and its sources are not among those of the server
//! package (`flake.nix`), so a change here deploys nothing.
//!
//! Tests run only below `scripts/menus-isolated.sh`, see `test`.

pub mod daemon;
pub mod settings;
pub mod shell;
pub mod subject;
#[cfg(test)]
pub mod test;
pub mod text;
pub mod tools;

#[cfg(feature = "menus-ask")]
pub mod ask;
#[cfg(feature = "menus-lists")]
pub mod coding;
#[cfg(feature = "menus-ask")]
pub mod context;
#[cfg(feature = "menus-lists")]
pub mod history;
#[cfg(feature = "menus-lists")]
pub mod projects;
#[cfg(feature = "menus-lists")]
pub mod schedules;

use std::path::PathBuf;
use std::pin::Pin;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, ValueEnum};

use self::daemon::Daemon;
use self::settings::Settings;
use self::shell::{FromShell, Shell, View};
use self::tools::Tools;
use crate::config::Config;

/// What the page of a menu says that is not built yet.
#[cfg(any(test, not(all(feature = "menus-ask", feature = "menus-lists"))))]
const NOT_BUILT: &str = "Not built yet";

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Menu {
    Ask,
    History,
    Projects,
    Schedules,
    Coding,
}

impl Menu {
    /// Its name for the launcher, and the id of its first page.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::History => "history",
            Self::Projects => "projects",
            Self::Schedules => "schedules",
            Self::Coding => "coding",
        }
    }
}

/// What another menu gives to `ask`. Such a question gets no context of the desktop: a reply to a
/// conversation should not take along the file under the cursor of some terminal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct About {
    /// A conversation or a turn.
    pub reply_to: Option<u64>,
    /// Interrupt what runs there, instead of waiting for it.
    pub interrupt: bool,
    pub project: Option<String>,
    /// Said in the line below the field, such as the title of the conversation.
    pub context: Option<String>,
}

/// A menu to open, by its own name or from another one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    /// Without [`About`], what the caller gave in its arguments and variables counts.
    Ask(Option<About>),
    History,
    Projects,
    Schedules,
    Coding,
}

impl Page {
    pub fn menu(&self) -> Menu {
        match self {
            Self::Ask(_) => Menu::Ask,
            Self::History => Menu::History,
            Self::Projects => Menu::Projects,
            Self::Schedules => Menu::Schedules,
            Self::Coding => Menu::Coding,
        }
    }
}

impl From<Menu> for Page {
    fn from(menu: Menu) -> Self {
        match menu {
            Menu::Ask => Self::Ask(None),
            Menu::History => Self::History,
            Menu::Projects => Self::Projects,
            Menu::Schedules => Self::Schedules,
            Menu::Coding => Self::Coding,
        }
    }
}

/// How a menu ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// The window is gone, or was told to close.
    Closed,
    /// Back on the page `parent`, whose view and rows that menu has to send again.
    Back,
}

/// Runs a menu to its end. `parent` is the page it was opened from. The menu that opened it gets no
/// events meanwhile.
pub fn open<'a>(
    page: Page,
    tools: &'a Tools,
    shell: &'a mut Shell,
    parent: Option<&'a str>,
) -> Pin<Box<dyn Future<Output = End> + Send + 'a>> {
    match page {
        #[cfg(feature = "menus-ask")]
        Page::Ask(about) => Box::pin(ask::run(tools, shell, parent, about)),
        #[cfg(feature = "menus-lists")]
        Page::History => Box::pin(history::run(tools, shell, parent)),
        #[cfg(feature = "menus-lists")]
        Page::Projects => Box::pin(projects::run(tools, shell, parent)),
        #[cfg(feature = "menus-lists")]
        Page::Schedules => Box::pin(schedules::run(tools, shell, parent)),
        #[cfg(feature = "menus-lists")]
        Page::Coding => Box::pin(coding::run(tools, shell, parent)),
        #[cfg(not(all(feature = "menus-ask", feature = "menus-lists")))]
        other => Box::pin(stub(other.menu(), shell, parent)),
    }
}

/// The page of a menu that is not built yet.
#[cfg(any(test, not(all(feature = "menus-ask", feature = "menus-lists"))))]
async fn stub(menu: Menu, shell: &mut Shell, parent: Option<&str>) -> End {
    shell.view(View {
        parent: parent.map(str::to_string),
        empty: Some(NOT_BUILT.to_string()),
        ..View::list(menu.name(), "")
    });
    shell.done();
    left(shell).await
}

/// Waits until the user leaves a page that has nothing to pick.
async fn left(shell: &mut Shell) -> End {
    while let Some(event) = shell.next().await {
        if let FromShell::Back(_) = event {
            return End::Back;
        }
    }
    End::Closed
}

/// The menus of Hey Computer for wayland-shell, which starts this program.
#[derive(Parser)]
#[command(name = "hey-computer-menus")]
struct Args {
    menu: Menu,
    /// For `ask`, the conversation or turn to reply to.
    args: Vec<String>,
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
            open(args.menu.into(), &tools, &mut shell, None).await;
            shell.close();
            shell.finish().await;
            tools.settle().await;
        }
        Err(error) => {
            // Without a page the window would only vanish.
            shell.view(View::list(args.menu.name(), ""));
            shell.done();
            shell.error(format!("{error:#}"));
            left(&mut shell).await;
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
    let variables = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)));
    let args = args.args.clone();
    Ok(Tools::new(settings, config, daemon, args, variables))
}

#[cfg(test)]
mod tests {
    use super::test::{Bench, FakeDaemon};
    use super::*;

    /// The Home Manager module looks for exactly this line.
    #[test]
    fn the_module_can_read_which_menus_are_built() {
        let mut menus: Vec<(&str, &str, bool)> = Vec::new();
        #[cfg(feature = "menus-ask")]
        menus.push(("ask", include_str!("ask.rs"), ask::READY));
        #[cfg(feature = "menus-lists")]
        menus.extend([
            ("history", include_str!("history.rs"), history::READY),
            ("projects", include_str!("projects.rs"), projects::READY),
            ("schedules", include_str!("schedules.rs"), schedules::READY),
            ("coding", include_str!("coding.rs"), coding::READY),
        ]);
        for (name, source, ready) in menus {
            let line = format!("\npub const READY: bool = {ready};\n");
            assert_eq!(source.matches(&line).count(), 1, "src/menus/{name}.rs");
        }
    }

    #[test]
    fn every_menu_has_its_name_on_the_command_line() {
        for menu in Menu::value_variants() {
            let args = Args::try_parse_from(["", menu.name(), "42", "--settings", "x"]).unwrap();
            assert_eq!(args.menu, *menu);
            assert_eq!(args.args, ["42"]);
            assert_eq!(Page::from(*menu).menu(), *menu);
        }
    }

    #[tokio::test]
    async fn a_menu_inside_of_another_returns_to_it() {
        let bench = Bench::new("mod-nested");
        let (mut shell, mut window) = bench.window();
        let menu = tokio::spawn(async move {
            shell.view(View::list("outer", "Outer…"));
            let inner = stub(Menu::Schedules, &mut shell, Some("outer")).await;
            shell.view(View::list("outer", "Outer again…"));
            (inner, left(&mut shell).await)
        });
        window.opened(&["list"]).await;
        window
            .until(|page| page.view.id == "schedules" && page.done)
            .await;
        assert_eq!(window.page.view.parent.as_deref(), Some("outer"));
        assert_eq!(window.page.view.empty.as_deref(), Some(NOT_BUILT));
        window.back().await;
        window
            .until(|page| page.view.placeholder.as_deref() == Some("Outer again…"))
            .await;
        window.cancel().await;
        assert_eq!(menu.await.unwrap(), (End::Back, End::Closed));
    }

    #[tokio::test]
    async fn every_menu_opens_with_its_name_and_closes() {
        for menu in Menu::value_variants() {
            let bench = Bench::new(&format!("mod-opens-{}", menu.name()));
            let tools = bench.tools(&FakeDaemon::start(&bench));
            let mut window = bench.open((*menu).into(), &tools);
            window.until(|page| page.view.id == menu.name()).await;
            assert_eq!(window.page.view.parent, None);
            window.cancel().await;
            window.closed().await;
        }
    }
}
