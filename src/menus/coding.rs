//! The coding sessions of all machines, live ones first.
//!
//! Typing filters the latest sessions. The typed text can also search all of them at the daemon,
//! whose results are a page of their own, so that Backspace leads back.

use super::history::list::{self, Answer, Board, List, Next, line, offer};
use super::shell::{Action, Icon, Other, Row, Shell, State, View, When};
use super::subject::Subject;
use super::text::{ago, clean, fill, join, trunc};
use super::tools::Tools;
use super::{End, Menu};
use crate::coding::{
    CodingCli, DiscoveredCodingSession, DiscoveredSessionStatus, ManagedSessionMeta,
};
use crate::copy;
use crate::store::{self, CodingSessionOwner, CodingSessionStatus};

/// Whether the menu is built. The Home Manager module reads this line and registers it then.
pub const READY: bool = true;

/// In the field.
const ICON: &str = "code";

/// How many sessions are asked for.
const LIMIT: usize = 80;

pub async fn run(tools: &Tools, shell: &mut Shell, parent: Option<&str>) -> End {
    let (board, news) = Board::new(tools, shell);
    let menu = Coding {
        board,
        parent: parent.map(str::to_string),
        latest: None,
        search: None,
    };
    list::run(menu, news, tools, shell).await
}

struct Coding {
    board: Board<Found, ()>,
    parent: Option<String>,
    /// Without a search.
    latest: Option<Found>,
    /// What is searched for, with its results.
    search: Option<(String, Option<Found>)>,
}

struct Found {
    /// What was searched for.
    query: Option<String>,
    sessions: Vec<DiscoveredCodingSession>,
    warnings: Vec<String>,
    /// Whether a server knows the sessions of several machines, and which of them this one is.
    server: bool,
    device: Option<String>,
    now_ms: i64,
}

/// Where a session runs.
enum Place {
    Here,
    Sandbox,
    /// On the machine with this name.
    Elsewhere(String),
}

fn place(session: &DiscoveredCodingSession, found: &Found) -> Place {
    let host = session.target_host.trim();
    if session.sandbox_id.is_some() || host == "sandbox" {
        return Place::Sandbox;
    }
    let device = host.strip_prefix("local:");
    // Without a server there is only this machine. With one, `local` is the server itself
    let here = match device {
        Some(device) => found.device.as_deref() == Some(device),
        None => !found.server,
    };
    if here {
        return Place::Here;
    }
    let name = session.target_host_name.as_deref().map(clean);
    let name = name.filter(|name| !name.is_empty());
    Place::Elsewhere(name.unwrap_or_else(|| clean(device.unwrap_or("server"))))
}

/// Every session has its own, also those with one id on two machines.
fn row_id(session: &DiscoveredCodingSession) -> String {
    let managed = session.managed.as_ref().map(|managed| managed.id.as_str());
    [
        session.cli.as_str(),
        &session.target_host,
        session.sandbox_id.as_deref().unwrap_or_default(),
        &session.session_id,
        managed.unwrap_or_default(),
    ]
    .join("/")
}

/// Of Computer, if that did not end.
fn managed(session: &DiscoveredCodingSession) -> Option<&ManagedSessionMeta> {
    let ended = |status| {
        matches!(
            status,
            CodingSessionStatus::Exited | CodingSessionStatus::Failed
        )
    };
    let managed = session.managed.as_ref()?;
    (!managed.id.is_empty() && !ended(managed.status)).then_some(managed)
}

/// Whether Computer works in it.
fn is_orchestrated(session: &DiscoveredCodingSession) -> bool {
    managed(session).is_some_and(|managed| managed.owner == CodingSessionOwner::Orchestrator)
}

fn can_hand_back(managed: &ManagedSessionMeta) -> bool {
    managed.status == CodingSessionStatus::HandedOff || managed.owner == CodingSessionOwner::User
}

fn state(session: &DiscoveredCodingSession) -> State {
    match session.status {
        _ if !session.is_live => State::Other,
        DiscoveredSessionStatus::NeedsAttention => State::Urgent,
        _ => State::Active,
    }
}

fn icon(session: &DiscoveredCodingSession) -> &'static str {
    match (state(session), session.cli) {
        (State::Urgent, _) => "question",
        (State::Active, _) => "working",
        (_, CodingCli::Agy) => "antigravity",
        (_, CodingCli::Claude) => "claude",
    }
}

/// What it does, or when it did something.
fn label(session: &DiscoveredCodingSession, now_ms: i64) -> String {
    let all = copy::shared();
    let words = &all.menus.coding;
    if !session.is_live {
        return ago(session.updated_at_ms, now_ms);
    }
    if session.status == DiscoveredSessionStatus::NeedsAttention {
        &all.turn.needs_input
    } else if is_orchestrated(session) {
        &words.live_computer
    } else if session.is_background_job {
        &words.live_background
    } else if session.status == DiscoveredSessionStatus::HandedOff {
        &words.live_taken_over
    } else {
        &words.live
    }
    .clone()
}

fn title(session: &DiscoveredCodingSession) -> String {
    let mut texts = [&session.title, &session.session_id].map(|text| clean(text));
    match texts.iter_mut().find(|text| !text.is_empty()) {
        Some(text) => std::mem::take(text),
        None => copy::shared().menus.row.untitled.clone(),
    }
}

/// The last part of its directory.
fn directory(session: &DiscoveredCodingSession) -> &str {
    let path = session.cwd.trim_end_matches('/');
    path.rsplit('/').next().unwrap_or_default()
}

/// The program, the directory, the project if that is called otherwise, and the machine.
fn about(session: &DiscoveredCodingSession, found: &Found, project: &str) -> [String; 4] {
    let words = &copy::shared().menus.coding;
    let program = match session.cli {
        CodingCli::Agy => "Antigravity",
        CodingCli::Claude => "Claude",
    };
    let directory = directory(session);
    let project = if project.eq_ignore_ascii_case(directory) {
        ""
    } else {
        project
    };
    let host = match place(session, found) {
        Place::Here => String::new(),
        Place::Sandbox => words.sandbox.clone(),
        Place::Elsewhere(host) => fill(&words.elsewhere, "host", host),
    };
    [
        program.to_string(),
        directory.to_string(),
        project.to_string(),
        host,
    ]
}

fn project(session: &DiscoveredCodingSession) -> &str {
    let managed = session.managed.as_ref();
    let own = session.project_slug.as_deref();
    own.or(managed.and_then(|managed| managed.project_slug.as_deref()))
        .unwrap_or_default()
}

fn row(session: &DiscoveredCodingSession, found: &Found) -> Row {
    let words = &copy::shared().menus.row;
    let project = project(session);
    let managed = session.managed.as_ref();
    let text = |text: &Option<String>| text.clone().unwrap_or_default();
    let status = serde_json::to_value(session.status).unwrap_or_default();
    let [program, directory, other_project, host] = about(session, found, project);
    let keywords = [
        session.cli.as_str(),
        status.as_str().unwrap_or_default(),
        if session.is_live {
            "live running active"
        } else {
            "stopped history"
        },
        if is_orchestrated(session) {
            "orchestrated orch managed"
        } else {
            ""
        },
        if session.is_background_job {
            "background bg"
        } else {
            ""
        },
        &directory,
        &session.cwd,
        project,
        &session.title,
        &session.session_id,
        managed.map_or("", |managed| &managed.id),
        &text(&session.tmux_session_name),
        &text(&session.tmux_window_name),
        &text(&session.tmux_pane_id),
        &host,
    ]
    .join(" ");
    let state = state(session);
    Row {
        subtitle: line([&program, &directory, &other_project, &host]),
        keywords: Some(clean(&keywords)),
        state: Some(state)
            .filter(|s| *s != State::Other)
            .into_iter()
            .collect(),
        actions: vec![
            Action::new("open", &words.open),
            Action::new("copy", &words.copy).key("alt+c"),
            Action::new("more", &words.more).key("alt+m"),
        ],
        ..Row::new(row_id(session), trunc(&title(session), 56))
    }
    .icon(icon(session))
    .hint(label(session, found.now_ms))
}

impl Coding {
    fn found(&self) -> Option<&Found> {
        match &self.search {
            Some((_, results)) => results.as_ref(),
            None => self.latest.as_ref(),
        }
    }

    fn find(&self, row: &str) -> Option<(&DiscoveredCodingSession, &Found)> {
        let found = self.found()?;
        let mut sessions = found.sessions.iter();
        let session = sessions.find(|session| row_id(session) == row)?;
        Some((session, found))
    }

    fn home(&self) -> String {
        match &self.search {
            Some((query, _)) => format!("search:{query}"),
            None => Menu::Coding.name().to_string(),
        }
    }

    /// Its window in tmux, or a new one that goes on with it.
    fn jump(&self, session: &DiscoveredCodingSession) {
        let words = &copy::shared().menus.coding;
        if session.session_id.is_empty() {
            return self.board.window.error(words.no_metadata.as_str());
        }
        let mut args = vec!["coding", "jump", "--tool", session.cli.as_str()];
        args.extend(["--id", session.session_id.as_str()]);
        for (option, value) in [
            ("--pane", session.tmux_pane_id.as_deref()),
            ("--cwd", Some(session.cwd.as_str())),
            ("--bg-id", session.bg_job_id.as_deref()),
        ] {
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                args.extend([option, value]);
            }
        }
        self.board.open(&args);
    }

    /// It opens a terminal, which has to come after this window.
    fn take_over(&self, managed: &ManagedSessionMeta) {
        self.board.open(&["coding", "takeover", &managed.id]);
        self.board.tools.wake();
    }
}

impl List for Coding {
    type Found = Found;
    type Extra = ();

    fn board(&mut self) -> &mut Board<Found, ()> {
        &mut self.board
    }

    fn load(&self) -> impl Future<Output = Answer<Found>> + Send + 'static {
        let daemon = self.board.tools.daemon.clone();
        let query = self.search.as_ref().map(|(query, _)| query.clone());
        async move {
            let (mut sessions, warnings) = daemon.coding(LIMIT, query.clone()).await?;
            let mut seen = std::collections::BTreeSet::new();
            sessions.retain(|session| seen.insert(row_id(session)));
            let server = daemon.is_remote();
            Ok(Found {
                query,
                sessions,
                warnings,
                server,
                device: if server { daemon.device_id() } else { None },
                now_ms: store::unix_timestamp_ms(),
            })
        }
    }

    fn take(&mut self, found: Found) {
        match &mut self.search {
            Some((query, results)) if Some(&*query) == found.query.as_ref() => {
                *results = Some(found);
            }
            None if found.query.is_none() => self.latest = Some(found),
            // Of a search that was left
            _ => {}
        }
    }

    fn page(&self) -> (View, Vec<Row>) {
        let all = copy::shared();
        let words = &all.menus.coding;
        let found = self.found();
        let empty = match &self.search {
            Some(_) => words.no_results.clone(),
            None => format!("{}\n{}", all.empty.coding_sessions, words.empty_hint),
        };
        let (parent, status) = match &self.search {
            Some((query, _)) => {
                let results = fill(&words.results, "query", trunc(query, 20));
                (Some(Menu::Coding.name().to_string()), Some(results))
            }
            None => (self.parent.clone(), None),
        };
        let busy = found.is_none() && self.board.loading();
        let view = View {
            parent,
            status,
            icon: Some(Icon::named(ICON)),
            busy,
            empty: found.map(|_| empty),
            // Without the text that a search was made of
            query: Some(String::new()),
            // Not before the rows, or Enter would search for what is about to be found
            other: (!busy).then(|| Other {
                id: "search".to_string(),
                label: words.search_all.clone(),
                when: When::Always,
                icon: Some(Icon::named("find")),
                ..Other::default()
            }),
            ..View::list(self.home(), &words.placeholder)
        };
        let rows = found.map(|found| found.sessions.iter().map(|s| row(s, found)).collect());
        (view, rows.unwrap_or_default())
    }

    fn submenu(&self, id: &str) -> Option<(View, Vec<Row>)> {
        let (session, found) = self.find(id)?;
        let words = &copy::shared().menus.coding;
        let [program, directory, _, host] = about(session, found, "");
        let subject = Subject {
            icon: icon(session).to_string(),
            state: state(session),
            title: title(session),
            label: label(session, found.now_ms),
            detail: join([program, directory, host]),
        };
        let place = place(session, found);
        let mut rows = Vec::new();
        if let (Place::Here, false) = (&place, session.session_id.is_empty()) {
            rows.push(offer("jump", "type", &words.open_in_tmux, ""));
        }
        let handles = &copy::shared().coding;
        if let Some(managed) = managed(session) {
            // One in a sandbox is only reached from a terminal
            if is_orchestrated(session) && !matches!(place, Place::Sandbox) {
                rows.push(offer("take-over", "continue", &handles.takeover, ""));
            }
            if can_hand_back(managed) {
                let back = Action::new("hand-back", &handles.handback);
                rows.push(Row {
                    actions: vec![back.confirm(&words.handback_confirm)],
                    ..offer("hand-back", "handback", &handles.handback, "")
                });
            }
        }
        if !session.session_id.is_empty() {
            rows.push(offer("copy", "copy", &words.copy_resume, ""));
        }
        if managed(session).is_some() {
            let stop = Action::new("stop", &words.stop);
            rows.push(Row {
                actions: vec![stop.confirm(&words.stop_confirm).danger()],
                ..offer("stop", "end", &words.stop, "")
            });
        }
        let page = subject.page("session", id, &self.home(), &words.actions);
        Some((list::actions(page, ICON), rows))
    }

    fn act(&mut self, id: &str, action: &str) -> Next {
        let Some((session, found)) = self.find(id) else {
            return Next::Stay;
        };
        let words = &copy::shared().menus.coding;
        let here = matches!(place(session, found), Place::Here);
        let daemon = self.board.tools.daemon.clone();
        let own = managed(session).cloned();
        match (action, own) {
            ("copy", _) if session.session_id.is_empty() => {
                self.board.window.error(words.no_id.as_str());
            }
            ("copy", _) => {
                let command = format!("{} --resume {}", session.cli.as_str(), session.session_id);
                self.board.copy(command);
            }
            ("take-over", Some(managed)) => self.take_over(&managed),
            ("hand-back", Some(managed)) => {
                let pane = session.tmux_pane_id.clone().filter(|_| here);
                self.board.act(id, action, async move {
                    daemon.hand_back(&managed.id, pane.as_deref()).await?;
                    Ok(words.handed_back.clone())
                });
            }
            ("stop", Some(managed)) => self.board.act(id, action, async move {
                daemon.stop_coding(&managed.id).await?;
                Ok(words.stopped.clone())
            }),
            ("jump", _) => self.jump(session),
            // It cannot be opened from here, but there is something else to do with it
            _ if !here => return list::more(self, id),
            (_, Some(managed)) if is_orchestrated(session) => self.take_over(&managed),
            _ => self.jump(session),
        }
        Next::Stay
    }

    /// Searches all sessions, or shows the latest ones again.
    fn typed(&mut self, text: &str) {
        let text = text.trim();
        let query = text.strip_prefix('/').unwrap_or(text).trim();
        self.search = (!query.is_empty()).then(|| (query.to_string(), None));
        list::load(self);
    }

    fn leave(&mut self) -> bool {
        let left = self.search.take().is_some();
        if left {
            list::load(self);
        }
        left
    }

    /// Each on a line of its own, as there is one for every machine that is off.
    fn warning(&self) -> Option<String> {
        let warnings = self.found()?.warnings.iter().map(|warning| clean(warning));
        let warnings: Vec<_> = warnings.filter(|text| !text.is_empty()).collect();
        Some(warnings.join("\n")).filter(|text| !text.is_empty())
    }

    fn refreshes(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::Page;
    use super::super::test::{Bench, FakeDaemon, Shown, Window};
    use super::*;
    use crate::protocol::{Reply, Request};

    const PUMP: &str = "claude/local//11111111-2222-3333-4444-555555555555/hc-1";
    const BEES: &str = "claude/local:device-greenhouse//22222222-3333-4444-5555-666666666666/";
    const SEEDS: &str = "agy/local//66666666-7777-8888-9999-000000000000/";

    async fn opened(tools: &Tools, bench: &Bench) -> Window {
        let mut window = bench.open(Page::Coding, tools);
        window
            .until(|page| !page.rows.is_empty() && !page.view.busy)
            .await;
        window
    }

    fn list(query: Option<&str>) -> Request {
        Request::CodingList {
            limit: Some(80),
            query: query.map(str::to_string),
            include_terminal: false,
            target: None,
        }
    }

    fn sessions() -> Vec<DiscoveredCodingSession> {
        match super::super::test::made_up(&list(None)) {
            Reply::CodingList { sessions, .. } => sessions,
            _ => unreachable!(),
        }
    }

    /// Answers with these sessions, and only with the last one to a search.
    fn answers(daemon: &FakeDaemon, sessions: Vec<DiscoveredCodingSession>) {
        daemon.answer(move |request| match request {
            Request::CodingList { query, .. } => Some(Reply::CodingList {
                sessions: match query {
                    Some(_) => sessions[sessions.len() - 1..].to_vec(),
                    None => sessions.clone(),
                },
                warnings: vec![],
            }),
            _ => None,
        });
    }

    fn on(id: &str) -> impl Fn(&Shown) -> bool {
        move |page| page.view.id == id && !page.rows.is_empty() && !page.view.busy
    }

    #[tokio::test]
    async fn sessions_and_warnings_are_shown() {
        let bench = Bench::new("coding-rows");
        let daemon = FakeDaemon::start(&bench);
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        assert_eq!(window.page.ids(), [PUMP, BEES, SEEDS]);
        let shown: Vec<_> = window
            .page
            .rows
            .iter()
            .map(|row| {
                (
                    row.title.as_str(),
                    row.subtitle.as_deref().unwrap(),
                    row.icon.as_ref().unwrap().name.as_deref().unwrap(),
                    row.state.first().copied().unwrap_or_default(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("Fix the pump", "Claude · garden", "working", State::Active),
                (
                    "Count the bees",
                    "Claude · bees · On greenhouse",
                    "question",
                    State::Urgent
                ),
                (
                    "Label the seeds",
                    "Antigravity · seeds",
                    "antigravity",
                    State::Other
                ),
            ]
        );
        let hint = |row: &str| window.page.row(row).hint.as_deref().unwrap();
        assert_eq!(hint(PUMP), "Live, by Computer");
        assert_eq!(hint(BEES), "Needs your input");
        let words = window.page.row(PUMP).keywords.as_deref().unwrap();
        for word in [
            "live",
            "orchestrated",
            "/home/me/garden",
            "hc-1",
            "pump",
            "%12",
        ] {
            assert!(words.contains(word), "{word}: {words}");
        }
        assert_eq!(window.error().await, "node greenhouse did not answer");
        assert_eq!(daemon.asked(), [list(None)]);
        window.cancel().await;
    }

    /// The shell selects the only row there is, and keeps it when others come.
    #[tokio::test]
    async fn a_search_is_only_offered_once_the_rows_are_there() {
        let bench = Bench::new("coding-early");
        let daemon = FakeDaemon::start(&bench);
        let mut window = bench.open(Page::Coding, &bench.tools(&daemon));
        for id in ["coding", "search:seeds"] {
            window.until(|page| page.view.id == id).await;
            assert!(window.page.view.busy);
            assert_eq!(window.page.view.other, None);
            window.until(|page| !page.rows.is_empty()).await;
            assert_eq!(window.page.view.other, None);
            window.until(|page| page.view.other.is_some()).await;
            assert!(!window.page.view.busy);
            window.act("", "search", "seeds").await;
        }
        window.cancel().await;
    }

    #[tokio::test]
    async fn a_search_can_be_tried_after_a_failure() {
        let bench = Bench::new("coding-failure");
        let daemon = FakeDaemon::start(&bench);
        daemon.refuse("no");
        let mut window = bench.open(Page::Coding, &bench.tools(&daemon));
        assert_eq!(window.error().await, "no");
        assert!(window.page.view.other.is_some());
        window.cancel().await;
    }

    #[tokio::test]
    async fn every_warning_has_its_own_line() {
        let bench = Bench::new("coding-warnings");
        let daemon = FakeDaemon::start(&bench);
        daemon.answer(|request| {
            let warnings = ["greenhouse is\noff", " ", "shed is off"];
            matches!(request, Request::CodingList { .. }).then(|| Reply::CodingList {
                sessions: sessions(),
                warnings: warnings.map(str::to_string).to_vec(),
            })
        });
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        assert_eq!(window.error().await, "greenhouse is off\nshed is off");
        window.cancel().await;
    }

    #[test]
    fn a_live_session_says_whose_it_is() {
        let mut session = sessions().remove(0);
        let label = |session: &DiscoveredCodingSession| label(session, session.updated_at_ms);
        assert_eq!(label(&session), "Live, by Computer");
        session.managed.as_mut().unwrap().status = CodingSessionStatus::Exited;
        session.is_background_job = true;
        assert_eq!(label(&session), "Live, in the background");
        session.is_background_job = false;
        session.status = DiscoveredSessionStatus::HandedOff;
        assert_eq!(label(&session), "Live, you took over");
        session.status = DiscoveredSessionStatus::Idle;
        assert_eq!(label(&session), "Live");
        session.is_live = false;
        assert_eq!(label(&session), "just now");
        assert_eq!(icon(&session), "claude");
        session.title = " ".to_string();
        assert_eq!(title(&session), session.session_id);
        session.session_id.clear();
        assert_eq!(title(&session), "(untitled)");
    }

    #[test]
    fn only_sessions_of_this_machine_are_here() {
        let mut found = Found {
            query: None,
            sessions: vec![],
            warnings: vec![],
            server: true,
            device: Some("laptop".to_string()),
            now_ms: 0,
        };
        let mut session = sessions().remove(0);
        let mut at = |host: &str, found: &Found| {
            session.target_host = host.to_string();
            match place(&session, found) {
                Place::Here => "here".to_string(),
                Place::Sandbox => "sandbox".to_string(),
                Place::Elsewhere(host) => host,
            }
        };
        assert_eq!(at("local:laptop", &found), "here");
        assert_eq!(at("local:other", &found), "other");
        assert_eq!(at("local", &found), "server");
        assert_eq!(at("sandbox", &found), "sandbox");
        found.server = false;
        found.device = None;
        assert_eq!(at("local", &found), "here");
        assert_eq!(at("", &found), "here");
        session.sandbox_id = Some("s".to_string());
        assert!(matches!(place(&session, &found), Place::Sandbox));
    }

    #[tokio::test]
    async fn enter_takes_over_or_opens_tmux() {
        for (row, call, wakes) in [
            (PUMP, "coding takeover hc-1", 1),
            (
                SEEDS,
                "coding jump --tool agy --id 66666666-7777-8888-9999-000000000000 \
                 --cwd /home/me/seeds",
                0,
            ),
        ] {
            let bench = Bench::new(&format!("coding-open-{wakes}"));
            let daemon = FakeDaemon::start(&bench);
            let tools = bench.tools(&daemon);
            let mut window = opened(&tools, &bench).await;
            window.pick(row, "open").await;
            assert!(window.closed().await);
            tools.settle().await;
            assert_eq!(bench.calls("hey-computer"), [call]);
            assert_eq!(bench.calls("wake").len(), wakes);
        }
    }

    #[tokio::test]
    async fn one_on_another_machine_only_shows_what_can_be_done() {
        let bench = Bench::new("coding-elsewhere");
        let daemon = FakeDaemon::start(&bench);
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        window.pick(BEES, "open").await;
        window.until(on(&format!("session:{BEES}"))).await;
        assert_eq!(window.page.ids(), ["copy"]);
        let body = window.page.view.body.as_ref().unwrap();
        assert_eq!(body.state, State::Urgent);
        assert_eq!(body.caption.as_deref(), Some("Needs your input"));
        assert_eq!(
            body.detail.as_deref(),
            Some("Claude · bees · On greenhouse")
        );
        window.cancel().await;
    }

    #[tokio::test]
    async fn what_can_be_done_depends_on_who_works_there() {
        let bench = Bench::new("coding-submenu");
        let daemon = FakeDaemon::start(&bench);
        let mut all = sessions();
        all[1] = DiscoveredCodingSession {
            session_id: "2".to_string(),
            ..all[0].clone()
        };
        all[1].managed.as_mut().unwrap().owner = CodingSessionOwner::User;
        all[2] = DiscoveredCodingSession {
            session_id: "3".to_string(),
            sandbox_id: Some("box".to_string()),
            ..all[0].clone()
        };
        let ids: Vec<String> = all.iter().map(row_id).collect();
        answers(&daemon, all);
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        for (id, order) in ids.iter().zip([
            &["jump", "take-over", "copy", "stop"][..],
            &["jump", "hand-back", "copy", "stop"][..],
            &["copy", "stop"][..],
        ]) {
            window.pick(id, "more").await;
            window.until(on(&format!("session:{id}"))).await;
            assert_eq!(window.page.ids(), order);
            let stop = &window.page.row("stop").actions[0];
            assert_eq!(stop.confirm.as_deref(), Some("Stop it?"));
            assert!(stop.danger);
            window.back().await;
            window.until(on("coding")).await;
        }
        window.pick(&ids[1], "more").await;
        window.until(on(&format!("session:{}", ids[1]))).await;
        let back = &window.page.row("hand-back").actions[0];
        assert_eq!(back.confirm.as_deref(), Some("Hand it back?"));
        window.pick("jump", "open").await;
        window.closed().await;
        let calls = bench.calls("hey-computer");
        assert!(calls.iter().all(|call| call.contains("--pane %12")));
    }

    #[tokio::test]
    async fn a_search_is_a_page_that_backspace_leaves() {
        let bench = Bench::new("coding-search");
        let daemon = FakeDaemon::start(&bench);
        answers(&daemon, sessions());
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        let other = window.page.view.other.clone().unwrap();
        assert_eq!((other.id.as_str(), other.when), ("search", When::Always));
        assert_eq!(other.label, "Search all sessions");
        assert_eq!(window.page.view.parent, None);

        window
            .act("", "search", "/ the seeds of the year before last")
            .await;
        let id = "search:the seeds of the year before last";
        window.until(on(id)).await;
        assert_eq!(window.page.ids(), [SEEDS]);
        let status = window.page.view.status.as_deref();
        assert_eq!(status, Some("Results for the seeds of the yea…"));
        assert_eq!(window.page.view.parent.as_deref(), Some("coding"));
        assert_eq!(
            daemon.asked().last(),
            Some(&list(Some("the seeds of the year before last")))
        );

        // Its submenus lead back to it
        window.pick(SEEDS, "more").await;
        window.until(on(&format!("session:{SEEDS}"))).await;
        window.back().await;
        window.until(on(id)).await;
        assert_eq!(window.page.view.query, None);

        window.back().await;
        window.until(on("coding")).await;
        assert_eq!(window.page.view.query.as_deref(), Some(""));
        assert_eq!(window.page.rows.len(), 3);

        // Nothing to search for is all
        window.act("", "search", " / ").await;
        window.until(|page| page.rows.len() == 3).await;
        window.cancel().await;
        window.closed().await;
        assert_eq!(daemon.asked().last(), Some(&list(None)));
    }

    #[tokio::test]
    async fn stopping_keeps_the_search() {
        let bench = Bench::new("coding-stop");
        let daemon = FakeDaemon::start(&bench);
        let mut all = sessions();
        all.reverse();
        answers(&daemon, all);
        let tools = bench.tools(&daemon);
        let mut window = opened(&tools, &bench).await;
        window.act("", "search", "pump").await;
        window.until(on("search:pump")).await;
        window.pick(PUMP, "more").await;
        window.until(on(&format!("session:{PUMP}"))).await;
        window.pick("stop", "stop").await;
        window.until(|page| page.note.is_some()).await;
        assert_eq!(window.page.note.as_deref(), Some("Stopped"));
        assert_eq!(window.page.view.id, "search:pump");
        let asked = daemon.asked();
        assert_eq!(
            asked[asked.len() - 2..],
            [
                Request::CodingStop {
                    id: "hc-1".to_string()
                },
                list(Some("pump"))
            ]
        );
        window.cancel().await;
        tools.settle().await;
        assert_eq!(bench.calls("wake"), ["now"]);
    }

    #[tokio::test]
    async fn a_session_is_handed_back_through_a_node() {
        let bench = Bench::new("coding-hand-back");
        let mut daemon = FakeDaemon::start(&bench);
        daemon.node = true;
        let mut all = sessions();
        all[0].managed.as_mut().unwrap().owner = CodingSessionOwner::User;
        answers(&daemon, all);
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        window.pick(PUMP, "more").await;
        window.until(on(&format!("session:{PUMP}"))).await;
        // `local` is the server here
        assert!(!window.page.ids().contains(&"jump"));
        window.pick("hand-back", "hand-back").await;
        window.until(|page| page.note.is_some()).await;
        assert_eq!(window.page.note.as_deref(), Some("Handed back"));
        assert_eq!(window.page.view.id, "coding");
        assert!(daemon.asked().contains(&Request::CodingHandback {
            id: "hc-1".to_string(),
            prompt: None
        }));
        window.cancel().await;
    }

    /// The daemon of this machine reads in its database that the program was closed on purpose.
    #[tokio::test]
    async fn a_session_of_this_machine_is_marked_before_it_is_handed_back() {
        let bench = Bench::new("coding-hand-back-here");
        let daemon = FakeDaemon::start(&bench);
        let mut all = sessions();
        let state_dir = bench.config().state_dir().unwrap();
        // Without a pane, or the test would ask tmux for it
        all[0].tmux_pane_id = None;
        let managed = all[0].managed.as_mut().unwrap();
        managed.owner = CodingSessionOwner::User;
        let record = serde_json::json!({
            "id": managed.id, "cli": "claude", "cwd": "/home/me/garden", "owner": "user",
            "status": "handed_off", "created_at_ms": 1, "updated_at_ms": 1,
        });
        let record = serde_json::from_value(record).unwrap();
        store::upsert_coding_session(&state_dir, &record).unwrap();
        answers(&daemon, all);
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        window.pick(PUMP, "more").await;
        window.until(on(&format!("session:{PUMP}"))).await;
        window.pick("hand-back", "hand-back").await;
        window.until(|page| page.note.is_some()).await;
        assert_eq!(window.page.note.as_deref(), Some("Handed back"));
        assert!(daemon.asked().contains(&Request::CodingHandback {
            id: "hc-1".to_string(),
            prompt: None
        }));
        let marked = store::get_coding_session(&state_dir, "hc-1").unwrap();
        assert!(marked.unwrap().handback_requested);
        window.cancel().await;
    }

    #[tokio::test]
    async fn the_command_to_go_on_is_copied() {
        let bench = Bench::new("coding-copy");
        let daemon = FakeDaemon::start(&bench);
        let tools = bench.tools(&daemon);
        let mut window = opened(&tools, &bench).await;
        window.pick(SEEDS, "copy").await;
        assert!(window.closed().await);
        tools.settle().await;
        let command = "agy --resume 66666666-7777-8888-9999-000000000000";
        assert_eq!(bench.clipboard(), command);
        let said = bench.calls("notify");
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].ends_with(&format!("Copied {command}")), "{said:?}");
    }

    #[tokio::test]
    async fn a_session_without_an_id() {
        let bench = Bench::new("coding-no-id");
        let daemon = FakeDaemon::start(&bench);
        let mut all = sessions();
        all[2].session_id.clear();
        let id = row_id(&all[2]);
        answers(&daemon, all);
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        window.pick(&id, "copy").await;
        assert_eq!(window.error().await, "No session ID to copy");
        window.pick(&id, "open").await;
        assert_eq!(window.error().await, "Session metadata unavailable");
        window.cancel().await;
    }

    #[tokio::test]
    async fn no_sessions_and_no_results() {
        let bench = Bench::new("coding-none");
        let daemon = FakeDaemon::start(&bench);
        daemon.answer(|_| {
            Some(Reply::CodingList {
                sessions: vec![],
                warnings: vec![],
            })
        });
        let mut window = bench.open(Page::Coding, &bench.tools(&daemon));
        window.until(|page| page.view.empty.is_some()).await;
        assert_eq!(
            window.page.view.empty.as_deref(),
            Some("No coding sessions\nOf Claude Code or Antigravity")
        );
        window.act("", "search", "pond").await;
        window
            .until(|page| page.view.id == "search:pond" && page.view.empty.is_some())
            .await;
        assert_eq!(window.page.view.empty.as_deref(), Some("No sessions found"));
        window.cancel().await;
    }
}
