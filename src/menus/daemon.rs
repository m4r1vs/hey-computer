//! What the menus ask the daemon, and what they say when it does not answer.
//!
//! Every request has a limit, and every failure is a [`Failure`] that a person can read. A menu
//! shows it above the rows it has and never takes "offline" for "empty". The way to the daemon is
//! looked up again for each request (see [`Transport::through_node`]), except for a direct
//! connection to a server, which is kept.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::config::Config;
use crate::copy;
use crate::ipc::NotRunning;
use crate::protocol::{FailReason, Reply, Request, Status};
use crate::transport::Transport;

/// For the answer to a request.
pub const LIMIT: Duration = Duration::from_secs(5);
/// Until a question is taken, which may have to load attachments first.
pub const ASK_LIMIT: Duration = Duration::from_secs(20);

/// Why a request came to nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    NotRunning,
    Locked,
    /// This machine's node runs, but has no connection to its server.
    Offline,
    Unanswered,
    /// In words of the daemon or of the system.
    Said(String),
}

impl std::error::Error for Failure {}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let copy = copy::shared();
        f.write_str(match self {
            Self::NotRunning => &copy.fail.agent_down,
            Self::Locked => &copy.menus.failure.locked,
            Self::Offline => &copy.menus.failure.offline,
            Self::Unanswered => &copy.menus.failure.unanswered,
            Self::Said(words) => words,
        })
    }
}

impl Failure {
    /// The words of an `error` reply.
    fn said(message: String) -> Self {
        if message == crate::node::NOT_CONNECTED {
            Self::Offline
        } else if message == crate::node::LOST_IN_FLIGHT {
            Self::Said(copy::shared().fail.may_have_arrived.clone())
        } else {
            Self::Said(message)
        }
    }

    /// Of a request that got no reply.
    fn of(error: &anyhow::Error, transport: &Transport) -> Self {
        // Can have parts of a reply in it.
        tracing::debug!("the daemon: {error:#}");
        if error.is::<NotRunning>() {
            Self::NotRunning
        } else if transport.is_direct_remote()
            && !error
                .chain()
                .any(|cause| cause.is::<tokio::time::error::Elapsed>())
        {
            Self::Offline
        } else {
            Self::Unanswered
        }
    }
}

type Answer<T> = Result<T, Failure>;

/// The daemon as the menus see it.
#[derive(Clone)]
pub struct Daemon {
    config: Arc<Config>,
    limit: Duration,
    /// The connection to a server, once there is one.
    direct: Arc<Mutex<Option<Transport>>>,
    /// That of a test, which must not look for the real daemon.
    fixed: Option<Transport>,
}

impl Daemon {
    pub fn new(config: Arc<Config>) -> Self {
        Self {
            config,
            limit: LIMIT,
            direct: Arc::default(),
            fixed: None,
        }
    }

    /// The daemon of a test.
    #[cfg(test)]
    pub fn at(config: Arc<Config>, transport: Transport, limit: Duration) -> Self {
        Self {
            config,
            limit,
            direct: Arc::default(),
            fixed: Some(transport),
        }
    }

    pub fn transport(&self) -> Answer<Transport> {
        if let Some(fixed) = &self.fixed {
            return Ok(fixed.clone());
        }
        let mut direct = self.direct.lock().expect("no menu panics with it");
        if let Some(kept) = &*direct {
            return Ok(Transport::through_node(&self.config).unwrap_or_else(|| kept.clone()));
        }
        let transport = Transport::resolve(&self.config, None, false)
            .map_err(|error| Failure::Said(format!("{error:#}")))?;
        if transport.is_direct_remote() {
            *direct = Some(transport.clone());
        }
        Ok(transport)
    }

    /// Whether the state is with a server. This machine then has no projects to change.
    pub fn is_remote(&self) -> bool {
        self.transport().map_or(true, |t| t.is_remote())
    }

    /// Never returns an `error` or `failed` reply; these are failures.
    pub async fn request(&self, request: &Request) -> Answer<Reply> {
        let transport = self.transport()?;
        let started = std::time::Instant::now();
        let reply = tokio::time::timeout(self.limit, transport.request(request)).await;
        tracing::debug!("{} took {:?}", request.kind_name(), started.elapsed());
        match reply {
            Err(_) => Err(Failure::Unanswered),
            Ok(Err(error)) => Err(Failure::of(&error, &transport)),
            Ok(Ok(Reply::Error { message })) => Err(Failure::said(message)),
            Ok(Ok(Reply::Failed {
                reason: FailReason::KeyringLocked,
                ..
            })) => Err(Failure::Locked),
            Ok(Ok(Reply::Failed { message, .. })) => Err(Failure::said(message)),
            Ok(Ok(reply)) => Ok(reply),
        }
    }

    pub async fn status(&self) -> Answer<Status> {
        match self.request(&Request::Status).await? {
            Reply::Status(status) => Ok(status),
            other => Err(unexpected(&other)),
        }
    }
}

/// A reply that does not fit the request, from a daemon of another version.
fn unexpected(reply: &Reply) -> Failure {
    tracing::debug!("unexpected reply: {reply:?}");
    Failure::Unanswered
}

#[cfg(feature = "menus-ask")]
mod ask {
    use super::*;
    use crate::cli::{Question, submit_ask};
    use crate::ipc::Unanswered;

    impl Daemon {
        /// Sends a question and returns the number of its turn once the daemon has taken it.
        #[allow(dead_code)] // until ask is built
        pub(crate) async fn ask(&self, question: Question) -> Answer<u64> {
            let transport = self.transport()?;
            let limit = ASK_LIMIT.min(self.limit * 4);
            let asked = submit_ask(&self.config, &transport, question, limit);
            // Connecting has no limit of its own.
            let asked = tokio::time::timeout(limit + Duration::from_secs(1), asked).await;
            let error = match asked {
                Err(_) => return Err(Failure::Unanswered),
                Ok(Ok((id, _))) => return Ok(id),
                Ok(Err(error)) => error,
            };
            if error.is::<NotRunning>() {
                return Err(Failure::NotRunning);
            }
            let lost = crate::node::LOST_IN_FLIGHT;
            match error.downcast_ref::<Unanswered>() {
                Some(Unanswered(why)) if why == lost => Err(Failure::said(why.clone())),
                Some(_) => Err(Failure::Unanswered),
                None => Err(Failure::said(format!("{error:#}"))),
            }
        }
    }
}

#[cfg(feature = "menus-lists")]
#[allow(dead_code)] // until the lists are built
mod lists {
    use super::*;
    use crate::cli::{
        ProjectListItem, ScheduleListEntry, enrich_schedule, enrich_schedule_from_turns,
        notify_projects_reload,
    };
    use crate::coding::DiscoveredCodingSession;
    use crate::projects::{self, ProjectStatus};
    use crate::store::{self, HistoryFeed, ScheduleRecord, TurnRecord};

    /// How many turns of a schedule are searched for its latest answer, as `schedule list` does.
    const RECENT_TURNS: usize = 10;

    impl Daemon {
        /// Active threads and the latest conversations, in the order to show them.
        pub(crate) async fn history(&self, limit: usize) -> Answer<HistoryFeed> {
            let request = Request::HistoryFeed {
                limit: Some(limit),
                lane: None,
                no_threads: false,
                include_failed: true,
                include_suppressed: false,
                include_hidden: false,
                project_slug: None,
                since_ms: None,
                query: None,
            };
            match self.request(&request).await? {
                Reply::HistoryFeed {
                    now_ms,
                    items,
                    active_threads,
                } => Ok(HistoryFeed {
                    now_ms,
                    query: None,
                    active_threads,
                    items,
                }),
                other => Err(unexpected(&other)),
            }
        }

        /// A turn with its whole question and answer.
        pub(crate) async fn turn(&self, id: u64) -> Answer<Option<TurnRecord>> {
            match self.request(&Request::TurnGet { id }).await? {
                Reply::Turn { turn } => Ok(turn.map(|turn| *turn)),
                other => Err(unexpected(&other)),
            }
        }

        /// `None` if there was nothing to cancel any more.
        pub(crate) async fn cancel(&self, conversation_id: u64) -> Answer<Option<u64>> {
            let request = Request::Cancel {
                id: Some(conversation_id),
                keep_coding: false,
            };
            match self.request(&request).await? {
                Reply::Cancelled { id } => Ok(id),
                other => Err(unexpected(&other)),
            }
        }

        /// All schedules. Through a server or a node they lack `latest_turn_id`, which
        /// [`Self::schedule`] has.
        pub(crate) async fn schedules(&self) -> Answer<Vec<ScheduleListEntry>> {
            let request = Request::ScheduleList {
                include_disabled: true,
            };
            let (list, running) = tokio::join!(self.request(&request), self.running_schedules());
            let schedules = match list? {
                Reply::ScheduleList { schedules } => schedules,
                other => return Err(unexpected(&other)),
            };
            let now_ms = store::unix_timestamp_ms();
            let state_dir = if self.is_remote() {
                None
            } else {
                self.config.state_dir().ok()
            };
            let enrich = move || {
                let entry = |job: ScheduleRecord| match &state_dir {
                    Some(dir) => enrich_schedule(dir, job, &running, now_ms, RECENT_TURNS).0,
                    None => enrich_schedule_from_turns(job, Vec::new(), &running, now_ms).0,
                };
                schedules.into_iter().map(entry).collect()
            };
            tokio::task::spawn_blocking(enrich)
                .await
                .map_err(|error| Failure::Said(error.to_string()))
        }

        /// One schedule by its name, with its latest turn. `None` if it was removed.
        pub(crate) async fn schedule(&self, name: &str) -> Answer<Option<ScheduleListEntry>> {
            let request = Request::ScheduleGet {
                target: name.to_string(),
                recent_turns_limit: Some(RECENT_TURNS),
            };
            let (detail, running) = tokio::join!(self.request(&request), self.running_schedules());
            match detail? {
                Reply::ScheduleDetail {
                    schedule,
                    recent_turns,
                } => Ok(schedule.map(|job| {
                    let now_ms = store::unix_timestamp_ms();
                    enrich_schedule_from_turns(job, recent_turns, &running, now_ms).0
                })),
                other => Err(unexpected(&other)),
            }
        }

        async fn running_schedules(&self) -> Vec<u64> {
            // Only a detail of the list, which is there without it.
            self.status()
                .await
                .map(|status| status.running_schedules)
                .unwrap_or_default()
        }

        pub(crate) async fn run_schedule(&self, name: &str) -> Answer<()> {
            let target = name.to_string();
            self.acknowledge(Request::ScheduleRun { target }).await
        }

        pub(crate) async fn enable_schedule(&self, name: &str, enabled: bool) -> Answer<()> {
            let target = name.to_string();
            self.acknowledge(Request::ScheduleSetEnabled { target, enabled })
                .await
        }

        pub(crate) async fn remove_schedule(&self, name: &str) -> Answer<()> {
            let target = name.to_string();
            self.acknowledge(Request::ScheduleRemove { target }).await
        }

        async fn acknowledge(&self, request: Request) -> Answer<()> {
            match self.request(&request).await? {
                Reply::Ok { .. } | Reply::Schedule { .. } | Reply::CodingResult { .. } => Ok(()),
                other => Err(unexpected(&other)),
            }
        }

        /// Projects of every status. From a server they have the defaults as `agent`.
        pub(crate) async fn projects(&self) -> Answer<Vec<ProjectListItem>> {
            let projects = match self
                .request(&Request::ProjectsList { include_all: true })
                .await?
            {
                Reply::ProjectsList { projects } => projects,
                other => return Err(unexpected(&other)),
            };
            let state_dir = if self.is_remote() {
                None
            } else {
                self.config.state_dir().ok()
            };
            let items = move || {
                let item = |summary: projects::ProjectSummary| ProjectListItem {
                    agent: state_dir
                        .as_ref()
                        .and_then(|dir| projects::load_agent_config(dir, &summary.slug).ok())
                        .unwrap_or_default(),
                    summary,
                };
                projects.into_iter().map(item).collect()
            };
            tokio::task::spawn_blocking(items)
                .await
                .map_err(|error| Failure::Said(error.to_string()))
        }

        /// What `projects set` does: it changes the note in the vault of this machine. There is no
        /// request for it, so with [`Self::is_remote`] it must not be offered.
        pub(crate) async fn set_project(
            &self,
            slug: &str,
            status: Option<ProjectStatus>,
            pinned: Option<bool>,
        ) -> Answer<projects::ProjectSummary> {
            let transport = self.transport()?;
            let socket = match (transport.is_remote(), transport.local_socket()) {
                (false, Some(socket)) => socket.to_path_buf(),
                _ => return Err(Failure::Offline),
            };
            let (config, slug) = (self.config.clone(), slug.to_string());
            let change = move || {
                let state_dir = config.state_dir()?;
                projects::update_project_meta(&config, &state_dir, &slug, status, pinned, None)
            };
            let changed = tokio::task::spawn_blocking(change)
                .await
                .map_err(|error| Failure::Said(error.to_string()))?
                .map_err(|error| Failure::Said(format!("{error:#}")))?;
            let _ = tokio::time::timeout(self.limit, notify_projects_reload(&socket)).await;
            Ok(changed)
        }

        /// Sessions, and what is wrong with a machine that was asked for them.
        pub(crate) async fn coding(
            &self,
            limit: usize,
            query: Option<String>,
        ) -> Answer<(Vec<DiscoveredCodingSession>, Vec<String>)> {
            let request = Request::CodingList {
                limit: Some(limit),
                query,
                include_terminal: false,
                target: None,
            };
            match self.request(&request).await? {
                Reply::CodingList { sessions, warnings } => Ok((sessions, warnings)),
                other => Err(unexpected(&other)),
            }
        }

        /// The number of this machine at its server, which `target_host` of its sessions ends in.
        pub(crate) fn device_id(&self) -> Option<String> {
            let state_dir = self.config.state_dir().ok()?;
            let dir = self.config.client.effective_cert_dir(&state_dir);
            crate::transport::load_enrolled_credentials(&dir)
                .ok()
                .map(|credentials| credentials.device_id)
        }

        pub(crate) async fn take_over(&self, id: &str) -> Answer<()> {
            let id = id.to_string();
            self.acknowledge(Request::CodingTakeover { id }).await
        }

        /// Closes the program in its pane first, where this machine knows it.
        pub(crate) async fn hand_back(&self, id: &str, pane: Option<&str>) -> Answer<()> {
            let transport = self.transport()?;
            if let (false, Some(socket)) = (transport.is_remote(), transport.local_socket()) {
                let state_dir = self
                    .config
                    .state_dir()
                    .map_err(|error| Failure::Said(format!("{error:#}")))?;
                let done = crate::coding::handback_pane(&state_dir, socket, pane, Some(id), None);
                return match tokio::time::timeout(ASK_LIMIT, done).await {
                    Err(_) => Err(Failure::Unanswered),
                    Ok(Ok(_)) => Ok(()),
                    Ok(Err(error)) if error.is::<NotRunning>() => Err(Failure::NotRunning),
                    Ok(Err(error)) => Err(Failure::Said(format!("{error:#}"))),
                };
            }
            let (id, prompt) = (id.to_string(), None);
            self.acknowledge(Request::CodingHandback { id, prompt })
                .await
        }

        pub(crate) async fn stop_coding(&self, id: &str) -> Answer<()> {
            let id = id.to_string();
            self.acknowledge(Request::CodingStop { id }).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::{Bench, FakeDaemon};
    use super::*;
    use crate::protocol::AgentState;

    #[tokio::test]
    async fn failures_are_said_in_plain_words() {
        let bench = Bench::new("daemon-failures");
        let mut fake = FakeDaemon::start(&bench);
        let daemon = bench.tools(&fake).daemon;
        assert_eq!(daemon.status().await.unwrap().agent, AgentState::Ready);

        for (message, failure, words) in [
            (
                crate::node::NOT_CONNECTED,
                Failure::Offline,
                "Computer is offline",
            ),
            (
                crate::node::LOST_IN_FLIGHT,
                Failure::Said("Connection lost. Your message may have arrived.".to_string()),
                "Connection lost. Your message may have arrived.",
            ),
            (
                "schedule not found",
                Failure::Said("schedule not found".to_string()),
                "schedule not found",
            ),
        ] {
            fake.refuse(message);
            let said = daemon.status().await.unwrap_err();
            assert_eq!(said, failure);
            assert_eq!(said.to_string(), words);
        }

        fake.answer(|_| {
            Some(Reply::Failed {
                id: 1,
                reason: FailReason::KeyringLocked,
                message: "the keyring is locked".to_string(),
            })
        });
        let said = daemon.status().await.unwrap_err();
        assert_eq!(said.to_string(), "Computer is locked");

        // Of another version, which answers something else.
        fake.answer(|_| Some(Reply::Accepted { id: 1 }));
        assert_eq!(daemon.status().await, Err(Failure::Unanswered));

        fake.limit = Duration::from_millis(50);
        fake.hang();
        let hasty = bench.tools(&fake).daemon;
        let said = hasty.status().await.unwrap_err();
        assert_eq!(said.to_string(), "Computer did not answer");

        fake.stop();
        let said = daemon.status().await.unwrap_err();
        assert_eq!(said.to_string(), "Computer is not running");
    }

    #[cfg(feature = "menus-ask")]
    #[tokio::test]
    async fn a_question_is_taken_or_the_reason_is_said() {
        use crate::cli::Question;
        let bench = Bench::new("daemon-ask");
        let fake = FakeDaemon::start(&bench);
        let daemon = bench.tools(&fake).daemon;
        let file = bench.dir().join("note.txt");
        std::fs::write(&file, "a note").unwrap();
        let question = || Question {
            text: "And with rye?".to_string(),
            files: vec![file.clone()],
            source: crate::protocol::InputSource::Typed,
            reply_to: Some(38),
            ..Question::default()
        };
        assert_eq!(daemon.ask(question()).await, Ok(46));
        let asked = fake.asked();
        let [
            Request::Ask {
                text,
                attachments,
                reply_to: Some(38),
                wait: false,
                depth: 0,
                ..
            },
        ] = asked.as_slice()
        else {
            panic!("{asked:?}");
        };
        assert_eq!(text, "And with rye?");
        assert_eq!(attachments[0].path, file);

        fake.refuse("too many threads queued (limit 3)");
        assert_eq!(
            daemon.ask(question()).await.unwrap_err().to_string(),
            "too many threads queued (limit 3)"
        );
        fake.refuse(crate::node::NOT_CONNECTED);
        assert_eq!(daemon.ask(question()).await, Err(Failure::Offline));
        let long = Question {
            text: "x".repeat(crate::protocol::MAX_PROMPT_TEXT_BYTES),
            ..Question::default()
        };
        let asked = fake.asked().len();
        let said = daemon.ask(long).await.unwrap_err().to_string();
        assert!(said.contains("more than"), "{said}");
        assert_eq!(fake.asked().len(), asked, "it is not even sent");
        fake.stop();
        assert_eq!(daemon.ask(question()).await, Err(Failure::NotRunning));
    }

    #[cfg(feature = "menus-lists")]
    #[tokio::test]
    async fn lists_have_what_the_command_line_shows() {
        let bench = Bench::new("daemon-lists");
        let fake = FakeDaemon::start(&bench);
        let daemon = bench.tools(&fake).daemon;

        let history = daemon.history(60).await.unwrap();
        assert_eq!((history.active_threads.len(), history.items.len()), (3, 3));
        let turn = daemon.turn(40).await.unwrap().unwrap();
        assert!(turn.answer.ends_with("Knead it less."));
        assert_eq!(daemon.turn(9).await.unwrap(), None);
        assert_eq!(daemon.cancel(41).await, Ok(Some(41)));

        let schedules = daemon.schedules().await.unwrap();
        assert_eq!(schedules[0].title, "Morning Brief");
        assert_eq!(schedules[1].mode, "reminder");
        let schedule = daemon.schedule("morning-digest").await.unwrap().unwrap();
        assert_eq!(schedule.latest_turn_id, Some(36));
        assert!(daemon.schedule("gone").await.unwrap().is_none());
        assert_eq!(daemon.run_schedule("morning-digest").await, Ok(()));
        assert_eq!(
            daemon.enable_schedule("morning-digest", false).await,
            Ok(())
        );
        let said = daemon.enable_schedule("gone", false).await.unwrap_err();
        assert_eq!(said.to_string(), "schedule `gone` not found");
        assert_eq!(daemon.remove_schedule("water-plants").await, Ok(()));

        let projects = daemon.projects().await.unwrap();
        assert_eq!(projects[0].summary.slug, "garden");
        assert_eq!(projects.len(), 3);

        let (sessions, warnings) = daemon.coding(80, None).await.unwrap();
        assert_eq!(sessions.len(), 3);
        assert_eq!(warnings, ["node greenhouse did not answer"]);
        assert_eq!(daemon.take_over("hc-1").await, Ok(()));
        assert_eq!(daemon.stop_coding("hc-1").await, Ok(()));
        assert_eq!(daemon.device_id(), None);
    }

    #[cfg(feature = "menus-lists")]
    #[tokio::test]
    async fn a_project_is_changed_in_the_vault_of_this_machine_only() {
        use crate::projects::ProjectStatus;
        let bench = Bench::new("daemon-projects");
        let vault = bench.dir().join("Vault");
        std::fs::create_dir_all(&vault).unwrap();
        let note = vault.join("Garden.md");
        std::fs::write(
            &note,
            "---\ntype: project\nslug: garden\nstatus: active\npinned: false\n---\n# Garden\n",
        )
        .unwrap();
        let mut fake = FakeDaemon::start(&bench);
        let mut config = bench.config();
        config.instructions.vault = vault;
        let config = Arc::new(config);
        let local = Daemon::at(config.clone(), fake.transport(), fake.limit);
        assert!(!local.is_remote());
        let done = Some(ProjectStatus::Done);
        let changed = local.set_project("garden", done, Some(true)).await.unwrap();
        assert!(changed.pinned && changed.status == ProjectStatus::Done);
        let written = std::fs::read_to_string(&note).unwrap();
        assert!(written.contains("status: done") && written.contains("pinned: true"));
        assert_eq!(fake.asked(), [Request::ProjectsReload]);
        assert!(local.set_project("gone", None, Some(true)).await.is_err());

        fake.node = true;
        let node = Daemon::at(config, fake.transport(), fake.limit);
        assert!(node.is_remote());
        assert!(node.set_project("garden", None, Some(false)).await.is_err());
        assert_eq!(node.hand_back("hc-1", Some("%12")).await, Ok(()));
        assert!(
            std::fs::read_to_string(&note)
                .unwrap()
                .contains("pinned: true")
        );
    }
}
