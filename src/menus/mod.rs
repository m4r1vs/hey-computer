//! The menus of Hey Computer in the desktop's launcher (`hey-computer-menus`): asking,
//! conversations, projects, schedules and coding sessions.
//!
//! The launcher is wayland-shell. It starts this program when a menu opens, shows the rows that
//! come on its standard output and writes on its standard input what the user does (`shell`). Rows
//! come from the daemon (`daemon`), and what the configuration decides is in a settings file
//! (`settings`). `list` is what all menus but `ask` have in common. `tools` starts programs, copies
//! and notifies, `subject` is the block above the actions of a submenu, `text` how times and lists
//! are written.
//!
//! - **One program for all menus.** Conversations and projects lead to `ask`, so the menus are
//!   pages of one window that open each other with [`open`] and return with [`End::Back`].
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

pub mod ask;
pub mod coding;
pub mod context;
pub mod daemon;
pub mod history;
pub mod list;
pub mod projects;
pub mod schedules;
pub mod settings;
pub mod shell;
pub mod subject;
#[cfg(test)]
pub mod test;
pub mod text;
pub mod tools;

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
        Page::Ask(about) => Box::pin(ask::run(tools, shell, parent, about)),
        Page::History => Box::pin(history::run(tools, shell, parent)),
        Page::Projects => Box::pin(projects::run(tools, shell, parent)),
        Page::Schedules => Box::pin(schedules::run(tools, shell, parent)),
        Page::Coding => Box::pin(coding::run(tools, shell, parent)),
    }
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
    use super::context::test as desktop;
    use super::test::{Bench, FakeDaemon, Shown};
    use super::*;
    use crate::protocol::{Reply, Request};

    #[test]
    fn every_menu_has_its_name_on_the_command_line() {
        for menu in Menu::value_variants() {
            let args = Args::try_parse_from(["", menu.name(), "42", "--settings", "x"]).unwrap();
            assert_eq!(args.menu, *menu);
            assert_eq!(args.args, ["42"]);
            assert_eq!(Page::from(*menu).menu(), *menu);
        }
    }

    fn on(id: &'static str) -> impl Fn(&Shown) -> bool {
        move |page| page.view.id == id && !page.rows.is_empty() && !page.view.busy
    }

    /// (question, reply to, project), if it takes nothing else along.
    fn asked(daemon: &FakeDaemon) -> Vec<(String, Option<u64>, Option<String>)> {
        let asked = daemon.asked().into_iter().filter_map(|request| {
            let Request::Ask {
                text,
                reply_to,
                project,
                attachments,
                ..
            } = request
            else {
                return None;
            };
            assert!(attachments.is_empty());
            Some((text, reply_to, project))
        });
        asked.collect()
    }

    /// On a desktop with a file manager, whose files are only for `ask` by its own name.
    #[tokio::test]
    async fn a_reply_is_asked_in_the_window_of_the_conversations() {
        let bench = Bench::new("mod-reply");
        let daemon = FakeDaemon::start(&bench);
        let (settings, _) = desktop::desktop(&bench);
        let tools = bench.tools_with(&daemon, settings, vec![], []);
        let mut window = bench.open(Page::History, &tools);
        window.until(on("history")).await;
        let rows = window.page.ids().join(" ");
        window.pick("38", "reply").await;
        window.until(|page| page.view.id == "ask").await;
        let view = &window.page.view;
        assert_eq!(view.parent.as_deref(), Some("history"));
        assert_eq!(view.placeholder.as_deref(), Some("Reply to #40…"));
        assert!(view.hint.as_ref().unwrap().starts_with("Bread without"));

        // Back to the list, and there again from the page of the conversation
        window.back().await;
        window.until(on("history")).await;
        assert_eq!(window.page.ids().join(" "), rows);
        window.pick("38", "more").await;
        window.until(on("conversation:38")).await;
        window.pick("reply", "").await;
        window.until(|page| page.view.id == "ask").await;
        let parent = window.page.view.parent.as_deref();
        assert_eq!(parent, Some("conversation:38"));
        window.back().await;
        window.until(on("conversation:38")).await;
        window.pick("reply", "").await;
        window.until(|page| page.view.id == "ask").await;
        window.submit("And with rye?").await;
        assert!(window.closed().await);
        tools.settle().await;
        let question = "And with rye?".to_string();
        assert_eq!(asked(&daemon), [(question, Some(40), None)]);
        assert!(bench.calls("hyprctl").is_empty());
    }

    #[tokio::test]
    async fn a_project_is_asked_about_in_its_window() {
        let bench = Bench::new("mod-project");
        let daemon = FakeDaemon::start(&bench);
        let tools = bench.tools(&daemon);
        let mut window = bench.open(Page::Projects, &tools);
        window.until(on("projects")).await;
        window.pick("garden", "ask").await;
        window.until(|page| page.view.id == "ask").await;
        let hint = window.page.view.hint.as_ref().unwrap();
        assert!(hint.starts_with("Project: garden"), "{hint}");
        window.submit("What is next?").await;
        assert!(window.closed().await);
        let (question, project) = ("What is next?".to_string(), "garden".to_string());
        assert_eq!(asked(&daemon), [(question, None, Some(project))]);
    }

    #[tokio::test]
    async fn without_conversations_there_are_the_schedules() {
        let bench = Bench::new("mod-schedules");
        let daemon = FakeDaemon::start(&bench);
        daemon.answer(|request| {
            matches!(request, Request::HistoryFeed { .. }).then(|| Reply::HistoryFeed {
                now_ms: 0,
                items: vec![],
                active_threads: vec![],
                older_unseen: vec![],
            })
        });
        let mut window = bench.open(Page::History, &bench.tools(&daemon));
        window.until(on("history")).await;
        assert_eq!(window.page.ids(), ["ask", "schedules"]);
        window.pick("schedules", "").await;
        window.until(on("schedules")).await;
        assert_eq!(window.page.view.parent.as_deref(), Some("history"));
        window.back().await;
        window.until(on("history")).await;
        window.cancel().await;
        window.closed().await;
    }

    #[tokio::test]
    async fn every_menu_opens_with_its_name_and_closes() {
        for menu in Menu::value_variants() {
            let bench = Bench::new(&format!("mod-opens-{}", menu.name()));
            let tools = bench.tools(&FakeDaemon::start(&bench));
            let mut window = bench.open((*menu).into(), &tools);
            window.until(|page| page.view.id == menu.name()).await;
            assert_eq!(window.page.view.parent, None);
            // The window has it already, with what was typed until now
            assert_eq!(window.page.view.query, None, "{menu:?}");
            window.cancel().await;
            window.closed().await;
        }
    }
}
