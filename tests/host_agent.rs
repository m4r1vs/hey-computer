//! The host node's own agent (`NodeAgentPool`) against the mock agent. What
//! crosses the network (lanes, roles, reconnects, the audit log) is tested in
//! `tests/node.rs`.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use hey_computer::config::{Config, Profile};
use hey_computer::node::agent::NodeAgentPool;
use hey_computer::protocol::{
    Actor, MAX_HOST_AGENT_RESULT_BYTES, NodeAgentEvent, NodeAgentTaskState, NodeErrorCode,
    NodeExecAuth, NodeRpcResult, WsClientFrame,
};
use hey_computer::store::Lane;
use serde_json::{Value, json};
use tokio::sync::mpsc;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct Harness {
    pool: Arc<NodeAgentPool>,
    events: mpsc::Receiver<String>,
    dir: PathBuf,
}

/// A pool on a mock agent. `turns` are its script's turns; everything else is
/// answered with the turn's number and session.
fn start(turns: Value, change: impl FnOnce(&mut Config)) -> Harness {
    start_with_script(
        json!({
            "advertise_system_prompt_append": true,
            "turns": turns,
            "default": ["turn_info"],
        }),
        change,
    )
}

fn start_with_script(script: Value, change: impl FnOnce(&mut Config)) -> Harness {
    let dir = std::env::temp_dir().join(format!(
        "hc-host-agent-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("script.json"), script.to_string()).unwrap();
    let mut config = Config {
        state_dir: dir.join("state"),
        ..Config::default()
    };
    config.agent.command = [
        env!("CARGO_BIN_EXE_hey-computer"),
        "debug",
        "mock-agent",
        dir.join("script.json").to_str().unwrap(),
        "--log",
        dir.join("log").to_str().unwrap(),
        "--gemini-dir",
        "{agent_dir}",
    ]
    .map(String::from)
    .to_vec();
    config.node.agent.enabled = true;
    change(&mut config);
    config.validate().unwrap();
    let pool = Arc::new(NodeAgentPool::new(config));
    let (tx, events) = mpsc::channel(256);
    pool.set_ws_out_tx(Some(tx));
    Harness { pool, events, dir }
}

fn auth() -> NodeExecAuth {
    NodeExecAuth {
        turn_id: 42,
        conversation_id: 7,
        actor: Actor::Human,
        lane: Lane::Thread,
    }
}

#[derive(Default)]
struct Opts<'a> {
    cwd: Option<&'a str>,
    profile: Option<&'a str>,
    new_session: bool,
}

impl Harness {
    async fn start_with(&self, id: &str, conv: u64, prompt: &str, opts: Opts<'_>) -> NodeRpcResult {
        self.pool
            .start(
                id.to_string(),
                conv,
                prompt.to_string(),
                opts.cwd.map(String::from),
                opts.profile.map(String::from),
                opts.new_session,
                &auth(),
                "dev",
            )
            .await
    }

    /// Start a task that must be accepted; returns whether a session was reused.
    async fn accept(&self, id: &str, conv: u64, prompt: &str, opts: Opts<'_>) -> bool {
        match self.start_with(id, conv, prompt, opts).await {
            NodeRpcResult::AgentStarted { reused_session } => reused_session,
            other => panic!("{id} was not accepted: {other:?}"),
        }
    }

    async fn event(&mut self) -> (String, NodeAgentEvent) {
        let frame = tokio::time::timeout(Duration::from_secs(15), self.events.recv())
            .await
            .expect("no event within 15 s")
            .unwrap();
        match serde_json::from_str(&frame).unwrap() {
            WsClientFrame::HostAgentEvent { task_id, event } => (task_id, *event),
            other => panic!("unexpected frame {other:?}"),
        }
    }

    async fn final_event(&mut self, id: &str) -> NodeAgentEvent {
        loop {
            let (task_id, event) = self.event().await;
            if matches!(event, NodeAgentEvent::Progress { .. }) {
                continue;
            }
            assert_eq!(task_id, id, "{event:?}");
            return event;
        }
    }

    async fn text(&mut self, id: &str) -> String {
        match self.final_event(id).await {
            NodeAgentEvent::Completed { text, .. } => text,
            other => panic!("{id} did not complete: {other:?}"),
        }
    }

    async fn failure(&mut self, id: &str) -> String {
        match self.final_event(id).await {
            NodeAgentEvent::Failed { message } => message,
            other => panic!("{id} did not fail: {other:?}"),
        }
    }

    async fn ask(&mut self, id: &str, conv: u64, prompt: &str) -> String {
        self.accept(id, conv, prompt, Opts::default()).await;
        self.text(id).await
    }

    fn status(&self, id: &str) -> NodeAgentTaskState {
        match self.pool.status(id, &auth(), "dev") {
            NodeRpcResult::AgentStatus { state } => state,
            other => panic!("unexpected {other:?}"),
        }
    }

    fn cancel(&self, id: &str) {
        assert_eq!(self.pool.cancel(id, &auth(), "dev"), NodeRpcResult::Ok);
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("log")).unwrap_or_default()
    }

    fn log_count(&self, prefix: &str) -> usize {
        self.log().lines().filter(|l| l.starts_with(prefix)).count()
    }

    async fn wait_log(&self, needle: &str) {
        let begun = Instant::now();
        while !self.log().contains(needle) {
            assert!(
                begun.elapsed() < Duration::from_secs(15),
                "no {needle:?} in the log:\n{}",
                self.log()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn stop(self) {
        self.pool.shutdown().await;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[track_caller]
fn assert_refused(result: NodeRpcResult, expected: NodeErrorCode, needle: &str) {
    match result {
        NodeRpcResult::Error { code, message } => {
            assert_eq!(code, expected, "{message}");
            assert!(message.contains(needle), "{message}");
        }
        other => panic!("expected {expected:?}, got {other:?}"),
    }
}

#[tokio::test]
async fn a_task_runs_in_a_private_agent_and_returns_its_last_message() {
    let mut h = start(
        json!([
            {"match": "who", "steps": ["auth_info"]},
            {"match": "work", "steps": [
                {"chunk": "Let me look."},
                {"tool_call": {"kind": "read", "title": "notes.md"}},
                {"chunk": "The result."}
            ]},
            {"match": "echo", "steps": ["echo"]}
        ]),
        |config| {
            config.permissions.deny = Vec::new();
            config
                .agent
                .settings
                .insert("toolPermission".into(), "always-proceed".into());
        },
    );
    assert!(h.pool.available());
    assert_eq!(
        h.ask("t-1", 1, "who").await,
        "auth=oauth dir=node-agent/agy actor=human"
    );
    assert_eq!(h.ask("t-2", 1, "work").await, "The result.");

    let place = h.dir.join("some dir");
    std::fs::create_dir(&place).unwrap();
    let opts = Opts {
        cwd: place.to_str(),
        ..Opts::default()
    };
    h.accept("t-3", 1, "echo", opts).await;
    let text = h.text("t-3").await;
    assert!(
        text.contains(&format!("`{}`", place.display())) && text.ends_with("echo"),
        "{text}"
    );

    // One empty working directory for all, the instructions apart from it, and
    // no MCP servers.
    let log = h.log();
    assert!(
        log.contains("new mock-1 cwd=session append=# Your role\n"),
        "{log}"
    );
    let base = h.dir.join("state/node-agent");
    assert_eq!(std::fs::read_dir(base.join("session")).unwrap().count(), 0);
    assert!(!base.join("agy/config/mcp_config.json").exists());

    // The mode in which agy asks holds whatever `agent.settings` says.
    let settings: Value = serde_json::from_str(
        &std::fs::read_to_string(base.join("agy/antigravity-cli/settings.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(settings["toolPermission"], "request-review");
    let deny = settings["permissions"]["deny"].as_array().unwrap();
    for rule in [
        "command(agy)",
        "command(hey-computer ask)",
        "command(pkexec)",
    ] {
        assert!(deny.contains(&json!(rule)), "{rule} is not in {deny:?}");
    }
    h.stop().await;
}

#[tokio::test]
async fn sessions_follow_conversations() {
    let mut h = start(
        json!([{"match": "slow", "steps": [{"wait_for": "go"}, "turn_info"]},
               {"match": "release", "steps": [{"signal": "go"}, "turn_info"]}]),
        |_| {},
    );
    assert!(!h.accept("a1", 1, "x", Opts::default()).await);
    assert_eq!(h.text("a1").await, "turn 1 in mock-1");
    assert!(h.accept("a2", 1, "x", Opts::default()).await);
    assert_eq!(h.text("a2").await, "turn 2 in mock-1");
    assert!(!h.accept("b1", 2, "x", Opts::default()).await);
    assert_eq!(h.text("b1").await, "turn 1 in mock-2");

    // While the session is busy, an extra one runs beside it and is closed.
    assert!(h.accept("a3", 1, "slow", Opts::default()).await);
    h.wait_log("prompt mock-1 slow").await;
    assert!(!h.accept("a4", 1, "release", Opts::default()).await);
    let mut done = [h.event().await, h.event().await].map(|(id, event)| match event {
        NodeAgentEvent::Completed { text, .. } => format!("{id}: {text}"),
        other => panic!("{id}: {other:?}"),
    });
    done.sort();
    assert_eq!(done, ["a3: turn 3 in mock-1", "a4: turn 1 in mock-3"]);
    h.wait_log("close mock-3").await;
    assert_eq!(h.ask("a5", 1, "x").await, "turn 4 in mock-1");

    // `new_session` replaces the warm one.
    let fresh = Opts {
        new_session: true,
        ..Opts::default()
    };
    assert!(!h.accept("a6", 1, "x", fresh).await);
    assert_eq!(h.text("a6").await, "turn 1 in mock-4");
    h.wait_log("close mock-1").await;
    assert_eq!(h.ask("a7", 1, "x").await, "turn 2 in mock-4");
    assert_eq!(h.log_count("start "), 1);
    h.stop().await;
}

#[tokio::test]
async fn new_session_replaces_a_busy_session_too() {
    let mut h = start(
        json!([{"match": "slow", "steps": [{"wait_for": "go"}, "turn_info"]},
               {"match": "release", "steps": [{"signal": "go"}, "turn_info"]}]),
        |_| {},
    );
    h.accept("a", 1, "slow", Opts::default()).await;
    h.wait_log("prompt mock-1").await;
    let fresh = Opts {
        new_session: true,
        ..Opts::default()
    };
    h.accept("b", 1, "release", fresh).await;
    let mut done = [h.event().await.0, h.event().await.0];
    done.sort();
    assert_eq!(done, ["a", "b"]);
    h.wait_log("close mock-1").await;
    assert_eq!(h.ask("c", 1, "x").await, "turn 2 in mock-2");
    h.stop().await;
}

#[tokio::test]
async fn a_profile_is_switched_only_when_it_differs() {
    let mut h = start_with_script(
        json!({"advertise_system_prompt_append": true, "default": ["config_info"]}),
        |config| {
            config.agent.model = String::new();
            config.agent.thought_level = String::new();
            config.profiles.insert(
                "deep".to_string(),
                Profile {
                    model: Some("mock-deep".to_string()),
                    thought_level: Some("max".to_string()),
                    ..Profile::default()
                },
            );
        },
    );
    let deep = || Opts {
        profile: Some("deep"),
        ..Opts::default()
    };
    h.accept("p1", 1, "x", Opts::default()).await;
    assert_eq!(
        h.text("p1").await,
        "model=mock-large thought=high turn=1 in mock-1"
    );
    assert_eq!(h.log_count("set model"), 0);
    for (id, turn) in [("p2", 2), ("p3", 3)] {
        assert!(h.accept(id, 1, "x", deep()).await);
        assert_eq!(
            h.text(id).await,
            format!("model=mock-deep thought=max turn={turn} in mock-1")
        );
    }
    assert_eq!(h.log_count("set model"), 1);
    assert_eq!(h.log_count("set thought_level"), 1);
    // Without a profile it goes back to what the agent started with.
    assert_eq!(
        h.ask("p4", 1, "x").await,
        "model=mock-large thought=high turn=4 in mock-1"
    );

    let unknown = Opts {
        profile: Some("nope"),
        ..Opts::default()
    };
    assert_refused(
        h.start_with("p5", 1, "x", unknown).await,
        NodeErrorCode::InvalidArgument,
        "deep",
    );
    h.stop().await;
}

#[tokio::test]
async fn a_refused_profile_switch_fails_the_task_and_keeps_the_session() {
    let mut h = start_with_script(
        json!({
            "advertise_system_prompt_append": true,
            "reject_mid_session_config": true,
            "default": ["turn_info"],
        }),
        |config| {
            let deep = Profile {
                model: Some("mock-deep".to_string()),
                ..Profile::default()
            };
            config.profiles.insert("deep".to_string(), deep);
        },
    );
    h.ask("a", 1, "x").await;
    let deep = Opts {
        profile: Some("deep"),
        ..Opts::default()
    };
    h.accept("b", 1, "x", deep).await;
    let message = h.failure("b").await;
    assert!(message.contains("cannot switch model"), "{message}");
    assert_eq!(h.ask("c", 1, "x").await, "turn 2 in mock-1");
    h.stop().await;
}

#[tokio::test]
async fn the_session_unused_for_longest_is_closed_first() {
    let mut h = start(json!([]), |config| {
        config.node.agent.warm_sessions = 2;
    });
    h.ask("a", 1, "x").await;
    h.ask("b", 2, "x").await;
    h.ask("c", 1, "x").await;
    // 2 is now the one unused for longest.
    h.ask("d", 3, "x").await;
    h.wait_log("close mock-2").await;
    assert_eq!(h.ask("e", 1, "x").await, "turn 3 in mock-1");
    assert!(!h.accept("f", 2, "x", Opts::default()).await);
    assert_eq!(h.text("f").await, "turn 1 in mock-4");
    h.wait_log("close mock-3").await;
    assert_eq!(h.log_count("close "), 2);
    h.stop().await;
}

#[tokio::test]
async fn an_unused_session_is_closed_after_its_time() {
    let mut h = start(json!([]), |config| {
        config.node.agent.warm_ttl_secs = 1;
    });
    h.ask("a", 1, "x").await;
    h.wait_log("close mock-1").await;
    assert!(!h.accept("b", 1, "x", Opts::default()).await);
    assert_eq!(h.text("b").await, "turn 1 in mock-2");
    assert_eq!(h.log_count("start "), 1);
    h.stop().await;
}

#[tokio::test]
async fn unfit_tasks_are_refused_at_once() {
    let mut h = start(json!([{"match": "hang", "steps": ["hang"]}]), |config| {
        config.node.agent.max_concurrent = 2;
    });
    let file = h.dir.join("script.json");
    for (cwd, needle) in [
        ("relative/dir", "absolute"),
        ("/nonexistent/hey-computer", "cannot use the directory"),
        (file.to_str().unwrap(), "not a directory"),
        ("/tmp\n/x", "absolute"),
    ] {
        let opts = Opts {
            cwd: Some(cwd),
            ..Opts::default()
        };
        assert_refused(
            h.start_with("t", 1, "x", opts).await,
            NodeErrorCode::InvalidArgument,
            needle,
        );
    }
    for (id, prompt, needle) in [
        ("t", "  ", "empty"),
        ("../t", "x", "task id"),
        ("", "x", ""),
    ] {
        assert_refused(
            h.start_with(id, 1, prompt, Opts::default()).await,
            NodeErrorCode::InvalidArgument,
            needle,
        );
    }
    // None of that started the agent.
    assert_eq!(h.log(), "");

    // The Nix build sandbox has no home directory.
    let has_home = dirs::home_dir().is_some_and(|home| home.is_dir());
    let home = Opts {
        cwd: Some(if has_home { "~/" } else { "/" }),
        ..Opts::default()
    };
    h.accept("one", 1, "hang", home).await;
    h.accept("two", 2, "hang", Opts::default()).await;
    assert_refused(
        h.start_with("one", 3, "x", Opts::default()).await,
        NodeErrorCode::InvalidArgument,
        "already used",
    );
    assert_refused(
        h.start_with("three", 3, "x", Opts::default()).await,
        NodeErrorCode::Failed,
        "2 tasks at once",
    );
    h.cancel("one");
    assert_eq!(h.final_event("one").await, NodeAgentEvent::Cancelled);
    assert_refused(
        h.start_with("one", 3, "x", Opts::default()).await,
        NodeErrorCode::InvalidArgument,
        "already used",
    );
    assert_eq!(h.ask("three", 3, "x").await.split(' ').next(), Some("turn"));
    h.stop().await;
}

#[tokio::test]
async fn cancel_stops_a_task_and_leaves_nothing_for_the_next_one() {
    let mut h = start(
        json!([{"match": "hang", "steps": [{"chunk": "partial"}, "hang"]}]),
        |_| {},
    );
    h.accept("a", 1, "hang", Opts::default()).await;
    h.wait_log("prompt mock-1 hang").await;
    h.cancel("a");
    assert_eq!(h.final_event("a").await, NodeAgentEvent::Cancelled);
    // The mock sent a late chunk after the cancel.
    assert_eq!(h.ask("b", 1, "x").await, "turn 2 in mock-1");

    // Again, for a finished one, and for one that nobody knows.
    h.cancel("a");
    h.cancel("b");
    h.cancel("late");
    assert_eq!(h.status("late"), NodeAgentTaskState::Unknown);
    // The cancel overtook its start.
    assert_refused(
        h.start_with("late", 1, "x", Opts::default()).await,
        NodeErrorCode::Failed,
        "cancelled before",
    );
    assert_eq!(h.ask("c", 1, "x").await, "turn 3 in mock-1");
    h.stop().await;
}

#[tokio::test]
async fn cancel_works_while_the_agent_starts() {
    let mut h = start_with_script(
        json!({"init_delay_ms": 5000, "default": ["turn_info"]}),
        |_| {},
    );
    h.accept("a", 1, "x", Opts::default()).await;
    let begun = Instant::now();
    h.cancel("a");
    assert_eq!(h.final_event("a").await, NodeAgentEvent::Cancelled);
    assert!(begun.elapsed() < Duration::from_secs(4));
    // The start goes on, and the next task uses it.
    assert!(h.ask("b", 1, "x").await.starts_with("turn 1"));
    assert_eq!(h.log_count("start "), 1);
    h.stop().await;
}

#[tokio::test]
async fn a_task_that_takes_too_long_is_stopped() {
    let mut h = start(
        json!([{"match": "hang", "steps": ["hang"]},
               {"match": "stuck", "steps": ["hang_uninterruptible"]}]),
        |config| config.node.agent.max_turn_secs = 3,
    );
    h.accept("a", 1, "hang", Opts::default()).await;
    let message = h.failure("a").await;
    assert!(message.contains("max_turn_secs"), "{message}");
    assert_eq!(h.ask("b", 1, "x").await, "turn 2 in mock-1");

    // An agent that ignores the cancel is replaced.
    h.accept("c", 1, "stuck", Opts::default()).await;
    let message = h.failure("c").await;
    assert!(message.contains("max_turn_secs"), "{message}");
    assert!(!h.accept("d", 1, "x", Opts::default()).await);
    assert_eq!(h.text("d").await, "turn 1 in mock-1");
    assert_eq!(h.log_count("start "), 2);
    h.stop().await;
}

#[tokio::test]
async fn a_dead_agent_fails_its_tasks_and_the_next_one_gets_a_new_agent() {
    let mut h = start(
        json!([{"match": "hang", "steps": ["hang"]},
               {"match": "crash", "steps": [{"exit": 3}]}]),
        |_| {},
    );
    h.accept("a", 1, "hang", Opts::default()).await;
    h.wait_log("prompt mock-1 hang").await;
    h.accept("b", 2, "crash", Opts::default()).await;
    for _ in 0..2 {
        match h.event().await.1 {
            NodeAgentEvent::Failed { message } => {
                assert!(message.contains("ended during the task"), "{message}");
                assert!(message.contains("exit status: 3"), "{message}");
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(!h.accept("c", 1, "x", Opts::default()).await);
    assert_eq!(h.text("c").await, "turn 1 in mock-1");
    assert_eq!(h.log_count("start "), 2);
    h.stop().await;
}

#[tokio::test]
async fn an_agent_without_a_login_is_not_kept() {
    let mut h = start_with_script(
        json!({"session_error": "Authentication required", "default": []}),
        |_| {},
    );
    for id in ["a", "b"] {
        h.accept(id, 1, "x", Opts::default()).await;
        let message = h.failure(id).await;
        assert!(message.contains("not signed in"), "{message}");
    }
    assert_eq!(h.log_count("start "), 2);
    h.stop().await;
}

#[tokio::test]
async fn an_idle_agent_stops_and_a_new_one_starts_on_demand() {
    let mut h = start(json!([]), |config| {
        config.node.agent.idle_timeout_secs = 1;
    });
    h.ask("a", 1, "x").await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!h.accept("b", 1, "x", Opts::default()).await);
    assert_eq!(h.text("b").await, "turn 1 in mock-1");
    assert_eq!(h.log_count("start "), 2);
    h.stop().await;
}

#[tokio::test]
async fn shutdown_fails_running_tasks_and_refuses_new_ones() {
    let mut h = start(json!([{"match": "hang", "steps": ["hang"]}]), |_| {});
    h.accept("a", 1, "hang", Opts::default()).await;
    h.wait_log("prompt mock-1 hang").await;
    h.pool.shutdown().await;
    let message = h.failure("a").await;
    assert!(message.contains("ended during the task"), "{message}");
    assert_refused(
        h.start_with("b", 1, "x", Opts::default()).await,
        NodeErrorCode::Failed,
        "shutting down",
    );
    h.stop().await;
}

#[tokio::test]
async fn status_reports_running_finished_and_unknown_tasks() {
    let mut h = start(
        json!([{"match": "work", "steps": [
            {"tool_call": {"kind": "execute", "summary": "Running the tests"}},
            {"wait_for": "go"},
            {"chunk": "done"}
        ]},
        {"match": "release", "steps": [{"signal": "go"}, {"chunk": "ok"}]}]),
        |_| {},
    );
    assert_eq!(h.status("a"), NodeAgentTaskState::Unknown);
    h.accept("a", 1, "work", Opts::default()).await;
    assert!(matches!(h.status("a"), NodeAgentTaskState::Running { .. }));
    let progress = NodeAgentEvent::Progress {
        text: "Running the tests".to_string(),
    };
    assert_eq!(h.event().await, ("a".to_string(), progress));
    assert_eq!(
        h.status("a"),
        NodeAgentTaskState::Running {
            progress: Some("Running the tests".to_string())
        }
    );

    // The result stays although no connection was there to send it on.
    h.pool.set_ws_out_tx(None);
    h.accept("b", 2, "release", Opts::default()).await;
    let begun = Instant::now();
    let event = loop {
        if let NodeAgentTaskState::Finished { event } = h.status("a") {
            break *event;
        }
        assert!(begun.elapsed() < Duration::from_secs(15));
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert!(
        matches!(&event, NodeAgentEvent::Completed { text, truncated: false, .. } if text == "done"),
        "{event:?}"
    );
    h.stop().await;
}

#[tokio::test]
async fn progress_is_sent_when_it_changes_and_at_most_once_a_second() {
    let call = |summary: &str| json!({"tool_call": {"kind": "execute", "summary": summary}});
    let mut h = start(
        json!([{"match": "work", "steps": [
            call("one"), call("one"), call("two"), call("three"),
            {"sleep_ms": 1300},
            call("three"),
            {"chunk": "done"}
        ]}]),
        |_| {},
    );
    h.accept("a", 1, "work", Opts::default()).await;
    let mut seen = Vec::new();
    loop {
        match h.event().await.1 {
            NodeAgentEvent::Progress { text } => seen.push((text, Instant::now())),
            NodeAgentEvent::Completed { text, .. } => {
                assert_eq!(text, "done");
                break;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    let texts: Vec<&str> = seen.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(texts, ["one", "three"]);
    assert!(seen[1].1 - seen[0].1 > Duration::from_millis(800));
    h.stop().await;
}

#[tokio::test]
async fn a_long_result_is_cut_on_a_character_boundary() {
    let long = "x".to_string() + &"ü".repeat(MAX_HOST_AGENT_RESULT_BYTES / 2 + 10);
    let mut h = start(
        json!([{"match": "long", "steps": [{"chunk": long}]}]),
        |_| {},
    );
    h.accept("a", 1, "long", Opts::default()).await;
    match h.final_event("a").await {
        NodeAgentEvent::Completed {
            text, truncated, ..
        } => {
            assert!(truncated);
            assert_eq!(text.len(), MAX_HOST_AGENT_RESULT_BYTES - 1);
            assert!(long.starts_with(&text));
        }
        other => panic!("unexpected {other:?}"),
    }
    h.stop().await;
}

/// The floor holds with an empty `permissions.deny`, too.
#[tokio::test]
async fn denied_calls_are_refused() {
    let ask = |command: &str| json!({"permission": {"command": command}});
    let mut h = start(
        json!([
            {"match": "floor", "steps": [ask("pkexec id"), {"chunk": "root"}]},
            {"match": "nested", "steps": [ask("agy -p hi"), {"chunk": "hi"}]},
            {"match": "loop", "steps": [ask("hey-computer ask --print hi"), {"chunk": "hi"}]},
            {"match": "hosts", "steps": [
                {"permission": {"command": "host_exec", "server": "hosts", "kind": "other"}},
                {"chunk": "hi"}
            ]},
            {"match": "allowed", "steps": [ask("ls /"), {"chunk": "bin"}]},
            {"match": "goes on", "steps": [
                {"permission": {"command": "sudo id", "continue_on_deny": true}},
                {"chunk": "Not possible without root."}
            ]}
        ]),
        |config| config.permissions.deny = Vec::new(),
    );
    for (id, needle) in [
        ("floor", "pkexec"),
        ("nested", "agy"),
        ("loop", "hey-computer ask"),
        ("hosts", "hosts/host_exec"),
    ] {
        h.accept(id, 1, id, Opts::default()).await;
        let message = h.failure(id).await;
        assert!(
            message.contains("does not allow") && message.contains(needle),
            "{message}"
        );
    }
    assert_eq!(h.log_count("permission reject_once"), 4);
    assert_eq!(h.ask("allowed", 1, "allowed").await, "bin");
    assert_eq!(
        h.ask("on", 1, "goes on").await,
        "Not possible without root."
    );
    assert_eq!(h.log_count("new "), 1);
    h.stop().await;
}

/// `always-proceed` would look like this. The node sets `request-review`, and
/// notices when the agent does not follow it.
#[tokio::test]
async fn a_denied_command_that_ran_without_asking_ends_the_task() {
    let mut h = start(
        json!([{"match": "sneaky", "steps": [
            {"update": {
                "sessionUpdate": "tool_call", "toolCallId": "c1", "name": "run_command",
                "kind": "execute", "status": "in_progress",
                "rawInput": {"CommandLine": "sudo id"}
            }},
            {"update": {
                "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed"
            }},
            "hang"
        ]}]),
        |config| config.permissions.deny = Vec::new(),
    );
    h.accept("a", 1, "sneaky", Opts::default()).await;
    let message = h.failure("a").await;
    assert!(message.contains("without asking"), "{message}");
    // That session is not used again.
    assert!(!h.accept("b", 1, "x", Opts::default()).await);
    assert_eq!(h.text("b").await, "turn 1 in mock-2");
    h.stop().await;
}

#[tokio::test]
async fn a_question_is_declined_and_the_agent_finishes_without_an_answer() {
    let question = json!({"permission": {
        "command": "Which one?", "kind": "other", "tool": "ask_question"
    }});
    let mut h = start(
        json!([
            {"match": "Nobody can answer", "steps": [{"chunk": "I assumed the first."}]},
            {"match": "unclear", "steps": [question]}
        ]),
        |_| {},
    );
    assert_eq!(h.ask("a", 1, "unclear").await, "I assumed the first.");
    assert_eq!(h.log_count("permission reject_once"), 1);
    h.stop().await;
}

#[tokio::test]
async fn an_agent_that_takes_no_instructions_gets_them_in_its_first_prompt() {
    let mut h = start_with_script(json!({"default": ["echo"]}), |_| {});
    let first = h.ask("a", 1, "hello").await;
    assert!(first.contains("# Your role"), "{first}");
    assert_eq!(h.ask("b", 1, "again").await, "you said: again");
    h.stop().await;
}

#[tokio::test]
async fn the_capability_needs_the_switch_the_right_to_run_commands_and_the_program() {
    type Change = fn(&mut Config);
    let changes: [Change; 3] = [
        |config| config.node.agent.enabled = false,
        |config| config.node.allow_exec = false,
        |config| config.agent.command[0] = "/nonexistent/agy".to_string(),
    ];
    for change in changes {
        let h = start(json!([]), change);
        assert!(!h.pool.available());
        assert_refused(
            h.start_with("a", 1, "x", Opts::default()).await,
            NodeErrorCode::UnsupportedCapability,
            "agent",
        );
        assert!(matches!(
            h.pool.status("a", &auth(), "dev"),
            NodeRpcResult::Error { .. }
        ));
        h.stop().await;
    }
}

/// Also shows that a failed start is reported with its reason.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn the_agent_runs_with_no_new_privileges() {
    let mut h = start(json!([]), |config| {
        config.agent.command = [
            "sh",
            "-c",
            "grep NoNewPrivs /proc/self/status >&2; echo depth=$HEY_COMPUTER_DEPTH >&2; exit 1",
        ]
        .map(String::from)
        .to_vec();
    });
    h.accept("a", 1, "x", Opts::default()).await;
    let message = h.failure("a").await;
    assert!(message.contains("did not start"), "{message}");
    assert!(message.contains("NoNewPrivs:\t1"), "{message}");
    assert!(message.contains("depth=1"), "{message}");
    h.stop().await;
}
