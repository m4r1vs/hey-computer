//! What a menu has at hand besides its window: the settings, the daemon, what its caller gave it,
//! and other programs.
//!
//! A program that outlives the menu (the app, a session in tmux) is started detached, in the
//! `scope` of the settings, and watched for a moment: one that fails at once says so in the window
//! if that is still there, else in a notification. For this the process stays a little after its
//! window, see [`Tools::settle`].

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::process::Command;
use tokio::task::JoinSet;

use super::daemon::{ASK_LIMIT, Daemon, Failure};
use super::settings::Settings;
use super::shell::Sender;
use crate::config::{Config, Present};
use crate::copy;
use crate::notify::{self, compose};
use crate::present::{self, Urgency};

/// The only variables that a caller can give to `ask`, together with `HEY_COMPUTER_SOCKET`. The
/// module names them one by one: with others, such as `HEY_COMPUTER_AGENT_TURN`, asking is refused,
/// and one is a secret.
pub const VARIABLES: [&str; 11] = [
    "HEY_COMPUTER_REPLY_TO",
    "HEY_COMPUTER_INTERRUPT",
    "HEY_COMPUTER_PROJECT",
    "HEY_COMPUTER_ATTACH_FILE",
    "HEY_COMPUTER_ATTACH_IMAGE",
    "HEY_COMPUTER_PROMPT_PREFIX",
    "HEY_COMPUTER_CONTEXT",
    "HEY_COMPUTER_POSE",
    "HEY_COMPUTER_DEFAULT_PROMPT",
    "HEY_COMPUTER_DEFAULT_LABEL",
    "HEY_COMPUTER_DEFAULT_HINT",
];

/// How long a program that was started can fail.
const WATCHED: Duration = Duration::from_secs(2);
/// How long the process stays after its window, at most. No request takes longer than a question.
const SETTLE: Duration = Duration::from_secs(ASK_LIMIT.as_secs() + 5);

#[derive(Clone)]
pub struct Tools {
    pub settings: Arc<Settings>,
    pub config: Arc<Config>,
    pub daemon: Daemon,
    /// Arguments of the menu.
    pub args: Arc<Vec<String>>,
    variables: Arc<BTreeMap<String, String>>,
    jobs: Arc<Mutex<JoinSet<()>>>,
}

impl Tools {
    /// `variables` as (name, value), of which only [`VARIABLES`] with a value are kept.
    pub fn new(
        settings: Settings,
        config: Arc<Config>,
        daemon: Daemon,
        args: Vec<String>,
        variables: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        let variables = variables
            .into_iter()
            .filter(|(name, value)| VARIABLES.contains(&name.as_str()) && !value.is_empty())
            .collect();
        Self {
            settings: Arc::new(settings),
            config,
            daemon,
            args: Arc::new(args),
            variables: Arc::new(variables),
            jobs: Arc::default(),
        }
    }

    /// `HEY_COMPUTER_<name>` of the caller, unless it is empty.
    pub fn variable(&self, name: &str) -> Option<&str> {
        self.variables
            .get(&format!("HEY_COMPUTER_{name}"))
            .map(String::as_str)
    }

    /// Goes on when the window is gone.
    pub fn spawn(&self, job: impl Future<Output = ()> + Send + 'static) {
        self.jobs.lock().expect("no job panics with it").spawn(job);
    }

    /// Tells the bar that something changed.
    pub fn wake(&self) {
        let Some((program, args)) = self.settings.wake.split_first() else {
            return;
        };
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        self.spawn(async move {
            // It is its own way to say that no bar runs.
            if let Err(error) = command.status().await {
                tracing::warn!("the wake command did not start: {error}");
            }
        });
    }

    /// Runs `hey-computer ARGS` detached, such as `view --turn-id 7`, and closes the window.
    pub fn open(&self, window: &Sender, args: &[&str]) {
        let mut command: Vec<OsString> = vec![self.settings.program().into()];
        if let Some(config) = &self.settings.config {
            command.extend(["--config".into(), config.into()]);
        }
        command.extend(args.iter().map(OsString::from));
        self.open_program(window, command, &copy::shared().menus.failure.not_opened);
    }

    /// The same for any program with its arguments. `failure` is what is said if it fails.
    pub fn open_program(&self, window: &Sender, command: Vec<OsString>, failure: &str) {
        let started = match self.start(command) {
            Ok(started) => started,
            Err(why) => {
                window.error(format!("{failure}: {why}"));
                return;
            }
        };
        window.close();
        let (tools, window) = (self.clone(), window.clone());
        let failure = failure.to_string();
        self.spawn(async move {
            if let Err(why) = started.watch().await {
                tools.report(&window, &failure, &why).await;
            }
        });
    }

    fn start(&self, command: Vec<OsString>) -> Result<Started, String> {
        let scope = self.settings.scope.iter().map(OsString::from);
        let mut command = scope.chain(command);
        let program = command.next().ok_or("no program")?;
        let shown = PathBuf::from(&program).display().to_string();
        let dir = crate::ipc::runtime_dir().unwrap_or_else(|_| std::env::temp_dir());
        let (log, stderr) =
            present::unlinked_log_file(&dir, "menu-stderr").map_err(|error| error.to_string())?;
        let mut start = Command::new(&program);
        for name in VARIABLES {
            start.env_remove(name);
        }
        let child = start
            .args(command)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr)
            .process_group(0)
            .spawn()
            .map_err(|error| format!("{shown}: {error}"))?;
        Ok(Started { child, log, shown })
    }

    /// Copies a text as it is. The window is up to the menu; that it worked or not is a
    /// notification. That has the beginning of the text, or only `said` for a text that nobody else
    /// should read.
    pub fn copy(&self, text: String, said: Option<&str>) {
        let (tools, said) = (self.clone(), said.map(str::to_string));
        self.spawn(async move {
            let Some(said) = said else {
                // It has told the user already.
                let _ = present::copy_to_clipboard(&tools.config.present, &text).await;
                return;
            };
            let silent = Present {
                notifications: false,
                ..tools.config.present.clone()
            };
            match present::copy_to_clipboard(&silent, &text).await {
                Ok(()) => tools.show(&said).await,
                Err(why) => {
                    let what = &copy::shared().menus.failure.not_copied;
                    tools.notify_failure(what, &why.to_string()).await;
                }
            }
        });
    }

    /// Says in a notification what was done by an action that closed the window.
    pub fn tell(&self, said: String) {
        let tools = self.clone();
        self.spawn(async move { tools.show(&said).await });
    }

    async fn show(&self, said: &str) {
        let notice = compose::notice(&copy::shared().brand.app, said, Urgency::Low);
        if let Err(error) = notify::show_once(&self.config.present, &notice).await {
            tracing::warn!("a notification could not be shown: {error}");
        }
    }

    /// Says what went wrong: in the window while there is one, else in a notification.
    pub async fn report(&self, window: &Sender, what: &str, why: &str) {
        if window.is_open() {
            window.error(format!("{what}: {why}"));
        } else {
            self.notify_failure(what, why).await;
        }
    }

    async fn notify_failure(&self, what: &str, why: &str) {
        let notification = compose::error(what, why);
        if let Err(error) = notify::show_once(&self.config.present, &notification).await {
            tracing::warn!("a failure could not be shown: {error}");
        }
    }

    /// The same for a request to the daemon.
    pub async fn fail(&self, window: &Sender, failure: &Failure) {
        if window.is_open() {
            window.error(failure.to_string());
        } else {
            let what = &copy::shared().menus.failure.refused;
            self.report(window, what, &failure.to_string()).await;
        }
    }

    /// Waits for the jobs, but not for one that hangs.
    pub async fn settle(&self) {
        let all = async {
            loop {
                // Jobs can start others.
                let mut jobs = std::mem::take(&mut *self.jobs.lock().expect("no job panics"));
                if jobs.is_empty() {
                    break;
                }
                while jobs.join_next().await.is_some() {}
            }
        };
        let _ = tokio::time::timeout(SETTLE, all).await;
    }
}

struct Started {
    child: tokio::process::Child,
    log: std::fs::File,
    shown: String,
}

impl Started {
    /// An error if it fails within [`WATCHED`].
    async fn watch(mut self) -> Result<(), String> {
        match tokio::time::timeout(WATCHED, self.child.wait()).await {
            Err(_) => Ok(()),
            Ok(Ok(status)) if status.success() => Ok(()),
            Ok(Ok(status)) => {
                let shown = PathBuf::from(&self.shown);
                let name = shown.file_name().unwrap_or(shown.as_os_str());
                Err(present::child_failure_detail(
                    &name.to_string_lossy(),
                    status,
                    &mut self.log,
                ))
            }
            Ok(Err(error)) => Err(format!("{}: {error}", self.shown)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::{Bench, FakeDaemon};
    use super::*;

    #[tokio::test]
    async fn only_the_named_variables_reach_a_menu() {
        let bench = Bench::new("tools-variables");
        let tools = bench.tools_with(
            &FakeDaemon::start(&bench),
            Settings::default(),
            vec![],
            [
                ("HEY_COMPUTER_PROJECT", "garden"),
                ("HEY_COMPUTER_CONTEXT", ""),
                ("HEY_COMPUTER_CALLER_TOKEN", "secret"),
            ],
        );
        assert_eq!(tools.variable("PROJECT"), Some("garden"));
        assert_eq!(tools.variable("CONTEXT"), None);
        assert_eq!(tools.variable("CALLER_TOKEN"), None);
    }

    #[tokio::test]
    async fn a_program_is_started_and_the_window_closes() {
        let bench = Bench::new("tools-open");
        let tools = bench.tools(&FakeDaemon::start(&bench));
        let (shell, mut window) = bench.window();
        tools.open(&shell.sender(), &["view", "--turn-id", "7"]);
        tools.wake();
        tools.settle().await;
        shell.finish().await;
        assert!(window.closed().await);
        assert_eq!(bench.calls("hey-computer"), ["view --turn-id 7"]);
        assert_eq!(bench.calls("wake"), ["now"]);
        assert!(bench.calls("notify").is_empty());
    }

    #[tokio::test]
    async fn a_failure_after_the_window_is_a_notification() {
        let bench = Bench::new("tools-late");
        let tools = bench.tools(&FakeDaemon::start(&bench));
        bench.program("hey-computer", "echo 'no such turn' >&2; exit 3");
        let (shell, _window) = bench.window();
        tools.open(&shell.sender(), &["view"]);
        tools.settle().await;
        let said = bench.calls("notify").join("\n");
        assert!(said.contains("Hey Computer could not be opened"), "{said}");
        assert!(said.contains("no such turn"), "{said}");
    }

    #[tokio::test]
    async fn a_program_that_is_not_there_is_an_error_in_the_window() {
        let bench = Bench::new("tools-missing");
        let tools = bench.tools(&FakeDaemon::start(&bench));
        let (shell, mut window) = bench.window();
        let command = vec![bench.dir().join("nothing").into()];
        tools.open_program(&shell.sender(), command, "Obsidian could not be opened");
        assert!(shell.is_open());
        let error = window.error().await;
        assert!(
            error.starts_with("Obsidian could not be opened: "),
            "{error}"
        );
        assert!(bench.calls("notify").is_empty());
    }

    #[tokio::test]
    async fn a_text_is_copied_as_it_is() {
        let bench = Bench::new("tools-copy");
        let tools = bench.tools(&FakeDaemon::start(&bench));
        tools.copy("two\nlines".to_string(), None);
        tools.settle().await;
        assert_eq!(bench.clipboard(), "two\nlines");
    }
}
