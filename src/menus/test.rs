//! For the tests of the menus: a fake daemon, a window, and a directory for everything else.
//!
//! A menu can cancel conversations, delete schedules and spend quota, so no test may ever reach
//! the daemon of whoever runs it. [`isolated`] ends the whole test process unless it runs below
//! `scripts/menus-isolated.sh` or in a Nix build, and everything here calls it first.
//!
//! `testdata/` has the replies of the fake daemon. All of it is made up.

use std::collections::BTreeMap;
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};
use tokio::net::UnixListener;
use tokio::task::JoinHandle;

use super::daemon::Daemon;
use super::settings::Settings;
use super::shell::{
    Back, Closed, FromShell, MAX_LINE, Opened, Pick, Reason, Row, Shell, State, ToShell, Typed,
    View,
};
use super::tools::Tools;
use super::{End, Page, open};
use crate::config::Config;
use crate::lines::{self, Line};
use crate::protocol::{self, Reply, Request};
use crate::transport::Transport;

/// How long a test waits for something that should come at once.
const PATIENCE: Duration = Duration::from_secs(10);

/// Ends the process, not only the test, unless nothing of the user can be reached.
pub fn isolated() {
    if let Err(why) = check_isolation(
        |name| std::env::var_os(name).map(PathBuf::from),
        real_home(),
    ) {
        eprintln!(
            "the tests of the menus must not run here: {why}\n\
             scripts/menus-isolated.sh cargo test --offline …"
        );
        std::process::exit(97);
    }
}

fn check_isolation(
    variable: impl Fn(&str) -> Option<PathBuf>,
    real_home: Option<PathBuf>,
) -> Result<(), String> {
    if variable("ISOLATED").as_deref() != Some(Path::new("1")) {
        return Err("ISOLATED is not 1".to_string());
    }
    let home = variable("HOME").ok_or("there is no HOME")?;
    let empty = || std::fs::read_dir(&home).is_ok_and(|mut entries| entries.next().is_none());
    if real_home.is_none_or(|real| real == home) && !empty() {
        return Err(format!("HOME is that of the user, {}", home.display()));
    }
    if let Some(socket) = variable("HEY_COMPUTER_SOCKET") {
        let runtime = variable("XDG_RUNTIME_DIR").ok_or("there is no XDG_RUNTIME_DIR")?;
        if !socket.starts_with(&runtime) || runtime.starts_with("/run/user") {
            return Err("HEY_COMPUTER_SOCKET is not one of a test".to_string());
        }
    }
    Ok(())
}

fn real_home() -> Option<PathBuf> {
    // SAFETY: the entry is copied before anything else asks for one; the menus' tests are the only
    // ones that do.
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        if entry.is_null() || (*entry).pw_dir.is_null() {
            return None;
        }
        let home = CStr::from_ptr((*entry).pw_dir);
        Some(PathBuf::from(home.to_string_lossy().into_owned()))
    }
}

/// A directory of one test with everything its menu can touch.
pub struct Bench {
    dir: PathBuf,
}

impl Bench {
    /// `name` has to be another one in each test.
    pub fn new(name: &str) -> Self {
        isolated();
        let dir = std::env::temp_dir().join(format!("hc-menus-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("state")).unwrap();
        for program in ["hey-computer", "wake", "notify", "clipboard", "open"] {
            let script = concat!(env!("CARGO_MANIFEST_DIR"), "/src/menus/testdata/program.sh");
            std::os::unix::fs::symlink(script, dir.join(program)).unwrap();
        }
        let bench = Self { dir };
        bench.program("clipboard", "cat >\"$dir/copied\"");
        bench
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// What a program does besides writing down that it was called, in `sh`. `$dir` is
    /// [`Self::dir`].
    pub fn program(&self, name: &str, script: &str) {
        std::fs::write(self.dir.join(format!("{name}.sh")), script).unwrap();
    }

    /// The arguments of each call, joined with spaces.
    pub fn calls(&self, name: &str) -> Vec<String> {
        std::fs::read_to_string(self.dir.join(format!("{name}.calls")))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    pub fn clipboard(&self) -> String {
        std::fs::read_to_string(self.dir.join("copied")).unwrap_or_default()
    }

    pub fn config(&self) -> Config {
        let program = |name: &str| vec![self.dir.join(name).to_string_lossy().into_owned()];
        let mut config = Config {
            state_dir: self.dir.join("state"),
            ..Config::default()
        };
        config.present.notifier = program("notify");
        config.present.clipboard = program("clipboard");
        config
    }

    pub fn settings(&self) -> Settings {
        Settings {
            program: Some(self.dir.join("hey-computer")),
            wake: vec![self.dir.join("wake").display().to_string(), "now".into()],
            open: Some(self.dir.join("open")),
            vault: Some("/home/me/Vault".into()),
            ..Settings::default()
        }
    }

    pub fn tools(&self, daemon: &FakeDaemon) -> Tools {
        self.tools_with(daemon, self.settings(), vec![], [])
    }

    pub fn tools_with<const N: usize>(
        &self,
        daemon: &FakeDaemon,
        settings: Settings,
        args: Vec<String>,
        variables: [(&str, &str); N],
    ) -> Tools {
        let config = Arc::new(self.config());
        let daemon = Daemon::at(config.clone(), daemon.transport(), daemon.limit);
        let variables = variables.map(|(name, value)| (name.to_string(), value.to_string()));
        Tools::new(settings, config, daemon, args, variables)
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

type Answers = dyn Fn(&Request) -> Option<Reply> + Send + Sync;

/// Listens on a socket in the directory of the test and answers from `testdata/`.
pub struct FakeDaemon {
    socket: PathBuf,
    asked: Arc<Mutex<Vec<Request>>>,
    answers: Arc<Mutex<Option<Arc<Answers>>>>,
    hangs: Arc<AtomicBool>,
    /// Whether its state is with a server, as through a host node.
    pub node: bool,
    /// How long its menus wait for it.
    pub limit: Duration,
    task: JoinHandle<()>,
}

impl FakeDaemon {
    pub fn start(bench: &Bench) -> Self {
        isolated();
        let socket = bench.dir().join("daemon.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let asked: Arc<Mutex<Vec<Request>>> = Arc::default();
        let answers: Arc<Mutex<Option<Arc<Answers>>>> = Arc::default();
        let hangs: Arc<AtomicBool> = Arc::default();
        let accepting = accept(listener, asked.clone(), answers.clone(), hangs.clone());
        let task = tokio::spawn(accepting);
        Self {
            socket,
            asked,
            answers,
            hangs,
            node: false,
            limit: PATIENCE,
            task,
        }
    }

    pub fn transport(&self) -> Transport {
        if self.node {
            Transport::NodeProxySocket(self.socket.clone())
        } else {
            Transport::LocalSocket(self.socket.clone())
        }
    }

    /// Replaces the answers from now on. `None` leaves a request to `testdata/`.
    pub fn answer(&self, answers: impl Fn(&Request) -> Option<Reply> + Send + Sync + 'static) {
        *self.answers.lock().unwrap() = Some(Arc::new(answers));
    }

    /// Answers everything with an error, as a node without its server does.
    pub fn refuse(&self, message: &str) {
        let message = message.to_string();
        self.answer(move |_| {
            Some(Reply::Error {
                message: message.clone(),
            })
        });
    }

    /// Takes requests and never answers. Set `limit` first, or the test waits as long.
    pub fn hang(&self) {
        self.hangs.store(true, Ordering::Release);
    }

    /// The requests so far, without those for the status.
    pub fn asked(&self) -> Vec<Request> {
        let asked = self.asked.lock().unwrap();
        let telling = asked.iter().filter(|r| !matches!(r, Request::Status));
        telling.cloned().collect()
    }

    /// Nobody listens any more.
    pub fn stop(&self) {
        self.task.abort();
        let _ = std::fs::remove_file(&self.socket);
    }
}

impl Drop for FakeDaemon {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn accept(
    listener: UnixListener,
    asked: Arc<Mutex<Vec<Request>>>,
    answers: Arc<Mutex<Option<Arc<Answers>>>>,
    hangs: Arc<AtomicBool>,
) {
    while let Ok((stream, _)) = listener.accept().await {
        let (asked, answers, hangs) = (asked.clone(), answers.clone(), hangs.clone());
        tokio::spawn(async move {
            let (read, mut write) = stream.into_split();
            let mut read = BufReader::new(read);
            while let Ok(Line::Text(line)) =
                lines::read(&mut read, protocol::MAX_REQUEST_LINE).await
            {
                let request: Request = serde_json::from_str(&line).unwrap();
                asked.lock().unwrap().push(request.clone());
                if hangs.load(Ordering::Acquire) {
                    std::future::pending::<()>().await;
                }
                let answers = answers.lock().unwrap().clone();
                let reply = answers
                    .and_then(|answers| answers(&request))
                    .unwrap_or_else(|| made_up(&request));
                let line = protocol::encode(&reply) + "\n";
                if write.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
            }
        });
    }
}

fn reply(json: &str) -> Reply {
    serde_json::from_str(json).unwrap()
}

/// What the fake daemon says to a request.
pub fn made_up(request: &Request) -> Reply {
    let ok = |message: &str| Reply::Ok {
        message: message.to_string(),
    };
    match request {
        Request::Status => reply(include_str!("testdata/status.json")),
        Request::Ask { .. } => Reply::Accepted { id: 46 },
        Request::HistoryFeed { .. } => reply(include_str!("testdata/history.json")),
        Request::TurnGet { id: 40 } => reply(include_str!("testdata/turn.json")),
        Request::TurnGet { .. } => Reply::Turn { turn: None },
        Request::Cancel { id, .. } => Reply::Cancelled { id: *id },
        Request::ScheduleList { .. } => reply(include_str!("testdata/schedules.json")),
        Request::ScheduleGet { target, .. } if target == "morning-digest" => {
            reply(include_str!("testdata/schedule.json"))
        }
        Request::ScheduleGet { .. } => Reply::ScheduleDetail {
            schedule: None,
            recent_turns: vec![],
        },
        Request::ScheduleRun { .. } => ok("started"),
        Request::ScheduleSetEnabled { target, enabled } => {
            let Reply::ScheduleList { schedules } = reply(include_str!("testdata/schedules.json"))
            else {
                unreachable!()
            };
            match schedules.into_iter().find(|s| s.name == *target) {
                Some(mut schedule) => {
                    schedule.enabled = *enabled;
                    Reply::Schedule { schedule }
                }
                None => Reply::Error {
                    message: format!("schedule `{target}` not found"),
                },
            }
        }
        Request::ScheduleRemove { .. } => ok("deleted"),
        Request::ProjectsList { .. } => reply(include_str!("testdata/projects.json")),
        Request::ProjectsReload => ok("projects reloaded"),
        Request::CodingList { .. } => reply(include_str!("testdata/coding.json")),
        Request::CodingTakeover { id }
        | Request::CodingHandback { id, .. }
        | Request::CodingStop { id } => Reply::CodingResult {
            payload: serde_json::json!({ "id": id }),
        },
        other => Reply::Error {
            message: format!("the fake daemon does not know {}", other.kind_name()),
        },
    }
}

/// What the window shows, as the shell would keep it.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    pub view: View,
    pub rows: Vec<Row>,
    pub error: Option<String>,
    pub note: Option<String>,
    /// Whether the menu said that all rows are there.
    pub done: bool,
    pub closed: bool,
}

impl Shown {
    pub fn row(&self, id: &str) -> &Row {
        self.rows
            .iter()
            .find(|row| row.id == id)
            .unwrap_or_else(|| panic!("there is no row {id}: {self:#?}"))
    }

    pub fn ids(&self) -> Vec<&str> {
        self.rows.iter().map(|row| row.id.as_str()).collect()
    }

    fn apply(&mut self, message: ToShell) {
        assert!(!self.closed, "written after `close`: {message:?}");
        match message {
            ToShell::View(view) => {
                if view.id != self.view.id {
                    *self = Self::default();
                }
                self.view = *view;
            }
            ToShell::Row(row) => self.put(*row),
            ToShell::Rows(rows) => rows.into_iter().for_each(|row| self.put(row)),
            ToShell::Set(rows) => {
                let ids: BTreeMap<_, _> = rows.iter().map(|row| (&row.id, ())).collect();
                assert_eq!(ids.len(), rows.len(), "two rows have one id: {rows:#?}");
                self.rows = rows;
            }
            ToShell::Update(update) => {
                let row = self.rows.iter_mut().find(|row| row.id == update.id);
                let row = row.unwrap_or_else(|| panic!("an update of no row: {update:?}"));
                let text = |old: &mut Option<String>, new: Option<String>| {
                    if let Some(new) = new {
                        *old = Some(new).filter(|new| !new.is_empty());
                    }
                };
                row.title = update.title.unwrap_or(std::mem::take(&mut row.title));
                text(&mut row.subtitle, update.subtitle);
                text(&mut row.hint, update.hint);
                text(&mut row.value, update.value);
                row.icon = update.icon.or(row.icon.take());
                row.image = update.image.or(row.image.take());
                row.state = update.state.unwrap_or(std::mem::take(&mut row.state));
                row.actions = update.actions.unwrap_or(std::mem::take(&mut row.actions));
            }
            ToShell::Remove(ids) => self.rows.retain(|row| !ids.contains(&row.id)),
            ToShell::Clear(_) => self.rows.clear(),
            ToShell::Done(_) => self.done = true,
            ToShell::Error(error) => {
                self.note = None;
                self.error = Some(error.text).filter(|text| !text.is_empty());
            }
            ToShell::Note(note) => {
                self.error = None;
                self.note = Some(note.text);
            }
            ToShell::Close(_) => self.closed = true,
        }
    }

    fn put(&mut self, row: Row) {
        assert!(!row.id.is_empty(), "a row without an id: {row:?}");
        assert!(!row.state.contains(&State::Other), "{row:?}");
        match self.rows.iter_mut().find(|old| old.id == row.id) {
            Some(old) => *old = row,
            None => self.rows.push(row),
        }
    }
}

/// The shell's end of a menu.
pub struct Window {
    pub page: Shown,
    messages: BufReader<ReadHalf<DuplexStream>>,
    events: Option<WriteHalf<DuplexStream>>,
}

impl Bench {
    /// A window without a menu, and what a menu would get for it.
    pub fn window(&self) -> (Shell, Window) {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (read, write) = tokio::io::split(theirs);
        let shell = Shell::new(BufReader::new(read), write);
        let (read, write) = tokio::io::split(ours);
        let window = Window {
            page: Shown::default(),
            messages: BufReader::new(read),
            events: Some(write),
        };
        (shell, window)
    }

    /// A window with a menu in it, which ends as in the program.
    pub fn open(&self, page: Page, tools: &Tools) -> Window {
        let (mut shell, window) = self.window();
        let tools = tools.clone();
        tokio::spawn(async move {
            let end = open(page, &tools, &mut shell, None).await;
            assert_eq!(end, End::Closed, "there is nothing to go back to");
            shell.close();
            shell.finish().await;
        });
        window
    }
}

impl Window {
    async fn send(&mut self, event: FromShell) {
        let line = serde_json::to_string(&event).unwrap() + "\n";
        let events = self.events.as_mut().expect("the window is closed");
        // A menu that ended does not read any more.
        let _ = events.write_all(line.as_bytes()).await;
    }

    pub async fn opened(&mut self, features: &[&str]) {
        let features = features.iter().map(|f| f.to_string()).collect();
        self.send(FromShell::Opened(Opened { v: 1, features }))
            .await;
    }

    /// Picks a row that is there. `action` is empty for Enter if the page has no actions.
    pub async fn pick(&mut self, id: &str, action: &str) {
        self.page.row(id);
        self.act(id, action, "").await;
    }

    /// The same without looking, for `other` and with something typed.
    pub async fn act(&mut self, id: &str, action: &str, query: &str) {
        self.page.error = None;
        let event = Pick {
            view: self.page.view.id.clone(),
            id: id.to_string(),
            ids: Vec::new(),
            action: action.to_string(),
            query: query.to_string(),
        };
        self.send(FromShell::Pick(event)).await;
    }

    pub async fn query(&mut self, text: &str) {
        let view = self.page.view.id.clone();
        let text = text.to_string();
        self.send(FromShell::Query(Typed { view, text })).await;
    }

    pub async fn submit(&mut self, text: &str) {
        self.page.error = None;
        let view = self.page.view.id.clone();
        let text = text.to_string();
        self.send(FromShell::Submit(Typed { view, text })).await;
    }

    /// Backspace in the empty field.
    pub async fn back(&mut self) {
        let view = self.page.view.id.clone();
        self.send(FromShell::Back(Back { view })).await;
    }

    /// Escape: the shell closes the window.
    pub async fn cancel(&mut self) {
        let reason = Reason::Cancelled;
        self.send(FromShell::Closed(Closed { reason })).await;
        self.events = None;
    }

    /// Reads one message, or `false` if the menu ended.
    async fn read(&mut self) -> bool {
        let line = tokio::time::timeout(PATIENCE, lines::read(&mut self.messages, MAX_LINE)).await;
        match line.unwrap_or_else(|_| panic!("nothing came any more: {:#?}", self.page)) {
            Ok(Line::Text(line)) => {
                self.page.apply(serde_json::from_str(&line).unwrap());
                true
            }
            _ => false,
        }
    }

    /// Waits until the page is as `ready` wants it.
    pub async fn until(&mut self, ready: impl Fn(&Shown) -> bool) -> &Shown {
        while !ready(&self.page) {
            assert!(self.read().await, "the menu ended: {:#?}", self.page);
        }
        &self.page
    }

    pub async fn error(&mut self) -> String {
        let page = self.until(|page| page.error.is_some()).await;
        page.error.clone().unwrap()
    }

    /// Reads to the end. Whether the menu closed the window itself.
    pub async fn closed(&mut self) -> bool {
        while self.read().await {}
        self.page.closed
    }
}

mod tests {
    use super::*;

    #[test]
    fn outside_of_a_sandbox_nothing_runs() {
        let home = std::env::temp_dir().join(format!("hc-menus-home-{}", std::process::id()));
        std::fs::create_dir_all(home.join("not-empty")).unwrap();
        let check = |variables: &[(&str, &str)], real: Option<&Path>| {
            check_isolation(
                |name| {
                    let found = variables.iter().find(|(key, _)| *key == name);
                    found.map(|(_, value)| PathBuf::from(value))
                },
                real.map(Path::to_path_buf),
            )
        };
        let shown = home.to_str().unwrap();
        let elsewhere = Path::new("/home/me");

        assert!(check(&[("HOME", shown)], Some(elsewhere)).is_err());
        assert!(check(&[("ISOLATED", "1")], Some(elsewhere)).is_err());
        let fine = [("ISOLATED", "1"), ("HOME", shown)];
        assert_eq!(check(&fine, Some(elsewhere)), Ok(()));
        // The home of the user, or nobody knows whose.
        assert!(check(&fine, Some(&home)).is_err());
        assert!(check(&fine, None).is_err());

        let runtime = home.with_file_name("runtime");
        let runtime = runtime.to_str().unwrap();
        let mut with_socket = vec![
            ("ISOLATED", "1"),
            ("HOME", shown),
            ("XDG_RUNTIME_DIR", runtime),
            ("HEY_COMPUTER_SOCKET", "/run/user/1000/hey-computer.sock"),
        ];
        assert!(check(&with_socket, Some(elsewhere)).is_err());
        with_socket[2].1 = "/run/user/1000";
        assert!(check(&with_socket, Some(elsewhere)).is_err());
        with_socket[2].1 = runtime;
        let ours = format!("{runtime}/hey-computer.sock");
        with_socket[3].1 = &ours;
        assert_eq!(check(&with_socket, Some(elsewhere)), Ok(()));

        std::fs::remove_dir_all(home.join("not-empty")).unwrap();
        assert_eq!(
            check(&fine, None),
            Ok(()),
            "an empty home has nothing in it"
        );
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn the_made_up_replies_are_replies() {
        // `include_str!` of each is parsed here, also those that no other test asks for.
        for request in [
            Request::Status,
            Request::TurnGet { id: 40 },
            Request::ScheduleGet {
                target: "morning-digest".to_string(),
                recent_turns_limit: None,
            },
            Request::ScheduleList {
                include_disabled: true,
            },
            Request::ProjectsList { include_all: true },
        ] {
            assert!(!matches!(made_up(&request), Reply::Error { .. }));
        }
    }
}
