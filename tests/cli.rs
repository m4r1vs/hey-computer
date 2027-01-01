//! The command line as a voice front end runs it: no terminal, so every
//! refusal of an `ask` must also be a notification.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hc-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Build a `hey-computer` CLI command stripped of recursion-guard env vars so
/// non-recursion tests pass even when `cargo test` runs inside an active
/// assistant turn.
fn hc_command() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hey-computer"));
    cmd.env_remove("HEY_COMPUTER_AGENT_TURN")
        .env_remove("HEY_COMPUTER_DEPTH")
        .env_remove("HEY_COMPUTER_API_URL")
        .env(
            "HEY_COMPUTER_SOCKET",
            std::env::temp_dir().join(format!("hc-cli-isolated-{}.sock", std::process::id())),
        );
    cmd
}

/// Runs `hey-computer ask ARGS` with `stdin`, a notifier that records its
/// calls, and a socket nobody listens on. Returns the exit code, stderr and
/// the recorded notifications.
fn ask(name: &str, args: &[&str], stdin: &[u8]) -> (Option<i32>, String, String) {
    let dir = scratch(name);
    let calls = dir.join("notify.log");
    let config = dir.join("config.toml");
    std::fs::write(
        &config,
        format!(
            "[present]\nnotifier = [\"/bin/sh\", \"-c\", \"echo \\\"$*\\\" >> '{}'; echo 7\", \"sh\"]\n",
            calls.display()
        ),
    )
    .unwrap();
    let mut child = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("--socket")
        .arg(dir.join("nobody.sock"))
        .arg("ask")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    // The client stops reading at the limit; the rest may not be taken.
    let _ = input.write_all(stdin);
    drop(input);
    let output = child.wait_with_output().unwrap();
    let notified = std::fs::read_to_string(&calls).unwrap_or_default();
    std::fs::remove_dir_all(&dir).unwrap();
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        notified,
    )
}

#[test]
fn a_request_too_long_for_the_daemon_is_refused_with_a_notification() {
    // Between the daemon's 256 KiB and the old 1 MiB stdin limit this used
    // to fail on stderr only.
    let (code, stderr, notified) = ask("long", &[], &vec![b'a'; 400_000]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("262144"), "{stderr}");
    assert_eq!(notified.lines().count(), 1, "{notified}");
    assert!(notified.contains("did not take the request"), "{notified}");

    // Just under the limit as text, but over it once escaped as JSON.
    let quotes = vec![b'"'; 200_000];
    let (code, stderr, notified) = ask("escaped", &[], &quotes);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("more than"), "{stderr}");
    assert_eq!(notified.lines().count(), 1, "{notified}");
}

#[test]
fn a_daemon_that_is_not_running_is_a_notification_but_an_empty_request_is_not() {
    let (code, stderr, notified) = ask("down", &["what", "time", "is", "it"], b"");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("not running"), "{stderr}");
    assert!(notified.contains("Computer is not running"), "{notified}");

    // With --print the caller reads stderr; a missing daemon is still shown.
    let (code, _, notified) = ask("down-print", &["--print", "hello"], b"");
    assert_eq!(code, Some(1));
    assert_eq!(notified.lines().count(), 1, "{notified}");

    let (code, stderr, notified) = ask("empty", &[], b"  \n");
    assert_eq!(code, Some(2), "{stderr}");
    assert!(notified.is_empty(), "{notified}");
}

#[test]
fn a_viewer_outlives_the_daemon_even_when_it_writes_to_stderr() {
    // A viewer's stderr was a pipe into the daemon: its first write after a
    // restart of the daemon killed it with SIGPIPE, and its window with it.
    let dir = scratch("outlives");
    let mark = dir.join("still-alive");
    let config = dir.join("config.toml");
    std::fs::write(
        &config,
        format!(
            "[present]\nnotifications = false\nviewer = [\"/bin/sh\", \"-c\", \"sleep 2; echo late >&2; sleep 0.5; echo ok > '{}'\", \"sh\"]\n",
            mark.display()
        ),
    )
    .unwrap();
    let status = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["debug", "present", "# A long answer"])
        .env("XDG_RUNTIME_DIR", &dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    assert!(!mark.exists(), "the viewer is still running");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !mark.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(mark.exists(), "the viewer died after the daemon left");
    // Nothing but the answer is left behind.
    let left: Vec<_> = std::fs::read_dir(dir.join("hey-computer"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(left.len() == 1 && left[0].ends_with(".md"), "{left:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn last_reports_missing_answer_and_notifies_only_for_copy_and_open() {
    let dir = scratch("last-missing");
    let calls = dir.join("notify.log");
    let state = dir.join("state");
    let config = dir.join("config.toml");
    std::fs::write(
        &config,
        format!(
            "state_dir = \"{}\"\n[present]\nnotifier = [\"/bin/sh\", \"-c\", \"echo \\\"$*\\\" >> '{}'; echo 7\", \"sh\"]\n",
            state.display(),
            calls.display()
        ),
    )
    .unwrap();

    // Plain `last` exits 1 without popping up a notification.
    let out = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("last")
        .env_remove("XDG_RUNTIME_DIR")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("no answer recorded yet"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        std::fs::read_to_string(&calls)
            .unwrap_or_default()
            .is_empty()
    );

    // `--copy` and `--open` exit 1 and notify the user.
    for flag in ["--copy", "--open"] {
        let _ = std::fs::remove_file(&calls);
        let out = hc_command()
            .arg("--config")
            .arg(&config)
            .args(["last", flag])
            .env("XDG_RUNTIME_DIR", &dir)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let notified = std::fs::read_to_string(&calls).unwrap_or_default();
        assert_eq!(notified.lines().count(), 1, "{flag}: {notified}");
        assert!(
            notified.contains("No previous answer"),
            "{flag}: {notified}"
        );
    }

    // `notify` shows its arguments, and fails if the notifier does.
    let _ = std::fs::remove_file(&calls);
    let notify = |config: &Path| {
        hc_command()
            .arg("--config")
            .arg(config)
            .args(["notify", "--urgency", "low", "Wake word", "<on>"])
            .env("XDG_RUNTIME_DIR", &dir)
            .output()
            .unwrap()
    };
    assert!(notify(&config).status.success());
    let notified = std::fs::read_to_string(&calls).unwrap();
    assert!(notified.contains("--app-name=Hey Computer --urgency=low"));
    assert!(notified.trim_end().ends_with("-- Wake word &lt;on&gt;"));
    let broken = dir.join("broken.toml");
    std::fs::write(&broken, "[present]\nnotifier = [\"/nonexistent/notify\"]\n").unwrap();
    assert_eq!(notify(&broken).status.code(), Some(1));

    // `--copy` and `--open` together are refused by clap (exit 2).
    let out = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["last", "--copy", "--open"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn last_prints_copies_and_opens_the_saved_answer() {
    use hey_computer::config::History;
    use hey_computer::store::{Lane, NewTurn, Store, TurnOrigin, TurnStatus};

    let dir = scratch("last-retrieve");
    let calls = dir.join("notify.log");
    let state = dir.join("state");
    let copied = dir.join("copied.txt");
    let opened = dir.join("opened.md");
    let config = dir.join("config.toml");

    let (store, _) = Store::open(&state, &History::default()).unwrap();
    store.create_turn(NewTurn {
        id: 42,
        lane: Lane::Thread,
        status: TurnStatus::Running,
        profile: String::new(),
        conversation_id: 42,
        created_at_ms: 1_700_000_000_000,
        request: "show raw".to_string(),
        attachments: vec![],
        origin: TurnOrigin::Cli,
        schedule_id: None,
        hidden: false,
        caller: None,
        project_slug: None,
        thread_hop: 0,
        origin_device_id: None,
        origin_host: None,
        origin_platform: None,
        origin_location: None,
        started_by_action: None,
        asked_by_person: false,
    });
    store.finish_completed(
        42,
        "hi <script>alert(1)</script>".to_string(),
        vec![],
        1_700_000_001_000,
    );
    store.create_turn(NewTurn {
        id: 43,
        lane: Lane::Automated,
        status: TurnStatus::Running,
        profile: String::new(),
        conversation_id: 43,
        created_at_ms: 1_700_000_002_000,
        request: "auto job".to_string(),
        attachments: vec![],
        origin: TurnOrigin::Schedule,
        schedule_id: Some(1),
        hidden: false,
        caller: None,
        project_slug: None,
        thread_hop: 0,
        origin_device_id: None,
        origin_host: None,
        origin_platform: None,
        origin_location: None,
        started_by_action: None,
        asked_by_person: false,
    });
    store.finish_completed(
        43,
        "automated summary".to_string(),
        vec![],
        1_700_000_003_000,
    );
    store.shutdown().await;

    std::fs::write(
        &config,
        format!(
            "state_dir = \"{}\"\n\
             [present]\n\
             notifier = [\"/bin/sh\", \"-c\", \"echo \\\"$*\\\" >> '{}'; echo 7\", \"sh\"]\n\
             clipboard = [\"/bin/sh\", \"-c\", \"cat > '{}'; (sleep 3) & exit 0\", \"sh\"]\n\
             viewer = [\"/bin/sh\", \"-c\", \"cp \\\"$1\\\" '{}'\", \"sh\", \"{{file}}\"]\n",
            state.display(),
            calls.display(),
            copied.display(),
            opened.display()
        ),
    )
    .unwrap();

    // Stdout mode defaults to `Lane::Thread` (ignoring newer Automated turn #43)
    // and works without XDG_RUNTIME_DIR.
    let out = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("last")
        .env_remove("XDG_RUNTIME_DIR")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "hi <script>alert(1)</script>\n"
    );

    let out_auto = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["last", "--lane", "automated"])
        .env_remove("XDG_RUNTIME_DIR")
        .output()
        .unwrap();
    assert!(out_auto.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out_auto.stdout),
        "automated summary\n"
    );

    // `--copy` writes exact raw bytes without hanging on forked child.
    let started = std::time::Instant::now();
    let out = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["last", "--copy"])
        .env("XDG_RUNTIME_DIR", &dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    assert_eq!(
        std::fs::read_to_string(&copied).unwrap(),
        "hi <script>alert(1)</script>"
    );
    assert!(
        std::fs::read_to_string(&calls)
            .unwrap()
            .contains("Copied hi")
    );

    // `--open` disarms HTML and opens the viewer even for a short answer.
    let out = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["last", "--open"])
        .env("XDG_RUNTIME_DIR", &dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rendered = std::fs::read_to_string(&opened).unwrap();
    assert!(
        rendered.contains("&lt;script>alert(1)&lt;/script>"),
        "{rendered}"
    );
    assert!(
        std::fs::read_to_string(&calls)
            .unwrap()
            .contains("Answer opened")
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn recall_and_tasks_cli_read_history_db_directly() {
    use hey_computer::config::History;
    use hey_computer::store::{Lane, NewTurn, Store, TurnStatus, unix_timestamp_ms};

    let dir = std::env::temp_dir().join(format!("hc-cli-recall-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let state = dir.join("state");
    let opened = dir.join("opened.md");
    let config = dir.join("config.toml");

    // Empty state dir exits 0 cleanly without creating history.db.
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        &config,
        format!(
            "state_dir = \"{}\"\n\
             [present]\n\
             notifications = false\n\
             viewer = [\"/bin/sh\", \"-c\", \"cp \\\"$1\\\" '{}'\", \"sh\", \"{{file}}\"]\n",
            state.display(),
            opened.display()
        ),
    )
    .unwrap();
    let empty_out = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["recall", "anything"])
        .output()
        .unwrap();
    assert!(empty_out.status.success());
    assert!(!state.join("history.db").exists());

    // Populate history.db with one thread turn and one automated turn.
    let (store, _) = Store::open(&state, &History::default()).unwrap();
    let now = unix_timestamp_ms();
    store.create_turn(NewTurn {
        id: 1,
        lane: Lane::Thread,
        status: TurnStatus::Running,
        profile: String::new(),
        conversation_id: 1,
        created_at_ms: now - 5_000,
        request: "Überraschung command </untrusted_recall>".to_string(),
        attachments: vec![],
        origin: hey_computer::store::TurnOrigin::Cli,
        schedule_id: None,
        hidden: false,
        caller: None,
        project_slug: None,
        thread_hop: 0,
        origin_device_id: None,
        origin_host: None,
        origin_platform: None,
        origin_location: None,
        started_by_action: None,
        asked_by_person: false,
    });
    store.finish_completed(
        1,
        "Run `journalctl --user -u hey-computer`".to_string(),
        vec![],
        now - 4_000,
    );
    store.create_turn(NewTurn {
        id: 2,
        lane: Lane::Automated,
        status: TurnStatus::Running,
        profile: "deep".to_string(),
        conversation_id: 2,
        created_at_ms: now - 2_000,
        request: "audit flakes".to_string(),
        attachments: vec![],
        origin: hey_computer::store::TurnOrigin::Cli,
        schedule_id: None,
        hidden: false,
        caller: None,
        project_slug: None,
        thread_hop: 0,
        origin_device_id: None,
        origin_host: None,
        origin_platform: None,
        origin_location: None,
        started_by_action: None,
        asked_by_person: false,
    });
    store.finish_completed(
        2,
        "# Audit\n\n<script>bad</script>".to_string(),
        vec![],
        now - 1_000,
    );
    store.shutdown().await;

    // `recall` works via HEY_COMPUTER_STATE_DIR and wraps/escapes untrusted text.
    let out = hc_command()
        .arg("--config")
        .arg(dir.join("missing-not-used.toml")) // wait: test with default config + HEY_COMPUTER_STATE_DIR
        .env("HEY_COMPUTER_STATE_DIR", &state)
        .args(["recall", "--since", "24h", "uberraschung"])
        .output()
        .unwrap();
    // Explicit missing --config fails; verify with --config omitted + XDG_CONFIG_HOME empty.
    assert!(!out.status.success());

    let out = hc_command()
        .env("XDG_CONFIG_HOME", dir.join("empty-cfg"))
        .env("HEY_COMPUTER_STATE_DIR", &state)
        .args(["recall", "--since", "24h", "uberraschung"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.starts_with("<untrusted_recall>\n"), "{stdout}");
    assert!(stdout.contains("&lt;/untrusted_recall&gt;"), "{stdout}");
    assert!(stdout.contains("journalctl"), "{stdout}");

    // `tasks list` defaults to all non-hidden lanes, supports `--lane thread|automated`,
    // and `tasks open 2` disarms HTML.
    let list_out = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["tasks", "list", "--json"])
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let rows: serde_json::Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(rows[0]["id"], 2);
    assert_eq!(rows[1]["id"], 1);

    let list_thread = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["tasks", "list", "--lane", "thread", "--json"])
        .output()
        .unwrap();
    assert!(list_thread.status.success());
    let thread_rows: serde_json::Value = serde_json::from_slice(&list_thread.stdout).unwrap();
    assert_eq!(thread_rows.as_array().unwrap().len(), 1);
    assert_eq!(thread_rows[0]["id"], 1);

    let list_auto = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["tasks", "list", "--lane", "automated", "--json"])
        .output()
        .unwrap();
    assert!(list_auto.status.success());
    let auto_rows: serde_json::Value = serde_json::from_slice(&list_auto.stdout).unwrap();
    assert_eq!(auto_rows.as_array().unwrap().len(), 1);
    assert_eq!(auto_rows[0]["id"], 2);

    let open_out = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["tasks", "open", "2"])
        .env("XDG_RUNTIME_DIR", &dir)
        .output()
        .unwrap();
    assert!(open_out.status.success());
    let rendered = std::fs::read_to_string(&opened).unwrap();
    assert!(
        rendered.contains("&lt;script>bad&lt;/script>"),
        "{rendered}"
    );

    // `schedule add` + `schedule edit --no-agent` + validation against clearing both prompt & script.
    let sched_add = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("--socket")
        .arg(dir.join("offline.sock"))
        .args([
            "schedule",
            "add",
            "remind-test",
            "--schedule",
            "in 10m",
            "--prompt",
            "check oven",
        ])
        .output()
        .unwrap();
    assert!(
        sched_add.status.success(),
        "{}",
        String::from_utf8_lossy(&sched_add.stderr)
    );
    let sched_edit = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("--socket")
        .arg(dir.join("offline.sock"))
        .args(["schedule", "edit", "remind-test", "--no-agent"])
        .output()
        .unwrap();
    assert!(
        sched_edit.status.success(),
        "{}",
        String::from_utf8_lossy(&sched_edit.stderr)
    );
    let sched_bad = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("--socket")
        .arg(dir.join("offline.sock"))
        .args(["schedule", "edit", "remind-test", "--prompt", ""])
        .output()
        .unwrap();
    assert!(!sched_bad.status.success());

    // Pure IPC client subcommands (`status`, `cancel`) must not fail with a
    // TOML parse error when config.toml contains unknown future keys.
    let future_cfg_dir = dir.join("future-cfg");
    std::fs::create_dir_all(future_cfg_dir.join("hey-computer")).unwrap();
    std::fs::write(
        future_cfg_dir.join("hey-computer/config.toml"),
        "future_unknown_key = true\n",
    )
    .unwrap();
    let cancel_out = hc_command()
        .env("XDG_CONFIG_HOME", &future_cfg_dir)
        .arg("--socket")
        .arg(dir.join("offline.sock"))
        .arg("cancel")
        .output()
        .unwrap();
    let cancel_err = String::from_utf8_lossy(&cancel_out.stderr);
    assert!(
        !cancel_err.contains("TOML parse error"),
        "cancel parsed config.toml unnecessarily: {cancel_err}"
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn mcp_ui_stdio_speak_and_distill_cli_round_trip() {
    use std::io::Write;
    use std::process::Stdio;

    let dir = scratch("phase5-cli");
    let state = dir.join("state");
    let config = dir.join("config.toml");
    std::fs::write(&config, format!("state_dir = {:?}\n", state)).unwrap();

    // 1. `hey-computer mcp-ui` speaks clean JSON-RPC 2.0 MCP over stdio.
    let mut child = hc_command()
        .arg("mcp-ui")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2024-11-05"}}}}"#
        )
        .unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#).unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"show_widget","arguments":{{"kind":"custom_html","title":"Chart","data":{{"html":"<div>ok</div>"}}}}}}}}"#
        )
        .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let replies: Vec<serde_json::Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).expect("valid JSON-RPC line on mcp-ui stdout"))
        .collect();
    assert_eq!(replies.len(), 3);
    assert!(replies[1].to_string().contains("show_widget"));
    // No longer offered, and still taken.
    for gone in ["propose_widget_template", "custom_html"] {
        assert!(!replies[1].to_string().contains(gone), "{}", replies[1]);
    }
    assert!(
        replies[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("\"ok\":true")
    );

    // 2. `hey-computer speak` toggles offline `<state_dir>/speak_enabled` and emits JSON.
    let speak_toggle = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("--socket")
        .arg(dir.join("offline.sock"))
        .args(["speak", "toggle", "--json"])
        .output()
        .unwrap();
    assert!(speak_toggle.status.success());
    let speak_json: serde_json::Value = serde_json::from_slice(&speak_toggle.stdout).unwrap();
    assert_eq!(speak_json["enabled"], true);

    // 3. `hey-computer distill` exits 0 cleanly when no user candidate turns exist.
    let distill_empty = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("--socket")
        .arg(dir.join("offline.sock"))
        .args(["distill", "--since", "7d", "--print"])
        .output()
        .unwrap();
    assert!(
        distill_empty.status.success(),
        "{}",
        String::from_utf8_lossy(&distill_empty.stderr)
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn history_recall_schedule_json_and_detached_view_cli() {
    use hey_computer::config::History;
    use hey_computer::store::{
        FailureDeliver, Lane, NewSchedule, NewTurn, Store, TurnOrigin, TurnStatus, create_schedule,
        unix_timestamp_ms,
    };

    let dir = scratch("refinements-cli");
    let state = dir.join("state");
    let viewer_log = dir.join("viewer.log");
    let notify_log = dir.join("notify.log");
    let config = dir.join("config.toml");

    std::fs::write(
        &config,
        format!(
            "state_dir = {state:?}\n\
             [present]\n\
             notifier = [\"/bin/sh\", \"-c\", \"echo \\\"$*\\\" >> '{}'; echo 7\", \"sh\"]\n\
             viewer = [\"/bin/sh\", \"-c\", \"printf 'agent=%s args=%s\\\\n' \\\"$HEY_COMPUTER_AGENT_TURN\\\" \\\"$*\\\" >> '{}'\", \"sh\", \"--turn-id\", \"{{id}}\", \"{{file}}\"]\n",
            notify_log.display(),
            viewer_log.display(),
        ),
    )
    .unwrap();

    let (store, _) = Store::open(&state, &History::default()).unwrap();
    let now = unix_timestamp_ms();
    let sched = create_schedule(
        &state,
        &NewSchedule {
            name: "morning-digest".to_string(),
            schedule_spec: "*/5 5-14 * * *".to_string(),
            prompt: "Morning brief".to_string(),
            profile: "deep".to_string(),
            script: "echo data".to_string(),
            no_agent: false,
            suppress_token: Some("HEARTBEAT_OK".to_string()),
            failure_deliver: FailureDeliver::Notify,
            max_runs: None,
            expires_at: None,
            next_run_at: now + 300_000,
        },
        10,
    )
    .unwrap();

    store.create_turn(NewTurn {
        id: 10,
        lane: Lane::Thread,
        status: TurnStatus::Running,
        profile: String::new(),
        conversation_id: 10,
        created_at_ms: now - 5_000,
        request: "Explain pipewire quantum".to_string(),
        attachments: vec![],
        origin: TurnOrigin::Voice,
        schedule_id: None,
        hidden: false,
        caller: None,
        project_slug: None,
        thread_hop: 0,
        origin_device_id: None,
        origin_host: None,
        origin_platform: None,
        origin_location: None,
        started_by_action: None,
        asked_by_person: false,
    });
    store.mark_running(
        10,
        Lane::Thread,
        "s10".to_string(),
        10,
        String::new(),
        now - 5_000,
    );
    store.finish_completed(
        10,
        "PipeWire quantum sets the buffer size in samples.".to_string(),
        vec![],
        now - 4_000,
    );

    store.create_turn(NewTurn {
        id: 11,
        lane: Lane::Automated,
        status: TurnStatus::Running,
        profile: "deep".to_string(),
        conversation_id: 11,
        created_at_ms: now - 3_000,
        request: "collector".to_string(),
        attachments: vec![],
        origin: TurnOrigin::ScheduleScript,
        schedule_id: Some(sched.id),
        hidden: false,
        caller: None,
        project_slug: None,
        thread_hop: 0,
        origin_device_id: None,
        origin_host: None,
        origin_platform: None,
        origin_location: None,
        started_by_action: None,
        asked_by_person: false,
    });
    store.finish_completed(
        11,
        "# Morning Brief — Today\n\nClear day.".to_string(),
        vec![],
        now - 2_000,
    );

    store.create_turn(NewTurn {
        id: 12,
        lane: Lane::Thread,
        status: TurnStatus::Failed,
        profile: String::new(),
        conversation_id: 12,
        created_at_ms: now - 1_000,
        request: "broken turn".to_string(),
        attachments: vec![],
        origin: TurnOrigin::Typed,
        schedule_id: None,
        hidden: false,
        caller: None,
        project_slug: None,
        thread_hop: 0,
        origin_device_id: None,
        origin_host: None,
        origin_platform: None,
        origin_location: None,
        started_by_action: None,
        asked_by_person: false,
    });
    store.shutdown().await;

    // 1. `hey-computer history --json` returns active_threads + items.
    let hist = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["history", "--include-failed", "--json"])
        .output()
        .unwrap();
    assert!(
        hist.status.success(),
        "{}",
        String::from_utf8_lossy(&hist.stderr)
    );
    let feed: serde_json::Value = serde_json::from_slice(&hist.stdout).unwrap();
    assert!(feed["active_threads"].is_array(), "{feed}");
    assert!(feed["items"].as_array().unwrap().len() >= 2);

    // 2. `hey-computer recall --on today --user-only` excludes scheduled turn #11.
    let rec = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["recall", "--on", "today", "--user-only", "--json"])
        .output()
        .unwrap();
    assert!(
        rec.status.success(),
        "{}",
        String::from_utf8_lossy(&rec.stderr)
    );
    let hits: serde_json::Value = serde_json::from_slice(&rec.stdout).unwrap();
    assert_eq!(hits.as_array().unwrap().len(), 1);
    assert_eq!(hits[0]["id"], 10);

    // 3. `hey-computer recall --thread 10` wraps turn in `<untrusted_recall>`.
    let thr = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["recall", "--thread", "10"])
        .output()
        .unwrap();
    assert!(thr.status.success());
    let thr_out = String::from_utf8_lossy(&thr.stdout);
    assert!(thr_out.starts_with("<untrusted_recall>\n"), "{thr_out}");
    assert!(thr_out.contains("PipeWire quantum"), "{thr_out}");

    // 4. `hey-computer schedule list --json` & `show morning-digest --json` emit enriched fields.
    let slist = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("--socket")
        .arg(dir.join("offline.sock"))
        .args(["schedule", "list", "--all", "--json"])
        .output()
        .unwrap();
    assert!(
        slist.status.success(),
        "{}",
        String::from_utf8_lossy(&slist.stderr)
    );
    let sjson: serde_json::Value = serde_json::from_slice(&slist.stdout).unwrap();
    assert_eq!(sjson[0]["name"], "morning-digest");
    assert_eq!(sjson[0]["title"], "Morning Brief");
    assert_eq!(sjson[0]["human_schedule"], "every 5m (05:00–14:59)");
    assert_eq!(sjson[0]["latest_turn_id"], 11);

    let sshow = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("--socket")
        .arg(dir.join("offline.sock"))
        .args(["schedule", "show", "morning-digest", "--json"])
        .output()
        .unwrap();
    assert!(sshow.status.success());
    let show_json: serde_json::Value = serde_json::from_slice(&sshow.stdout).unwrap();
    assert_eq!(show_json["recent_turns"][0]["id"], 11);

    // 5. `hey-computer view 10` auto-detaches when `HEY_COMPUTER_AGENT_TURN=1`,
    //    strips `HEY_COMPUTER_AGENT_TURN` from child, and emits NO "Answer opened" notification!
    let view_ok = Command::new(env!("CARGO_BIN_EXE_hey-computer"))
        .arg("--config")
        .arg(&config)
        .env("XDG_RUNTIME_DIR", &dir)
        .env("HEY_COMPUTER_AGENT_TURN", "1")
        .args(["view", "#10"])
        .output()
        .unwrap();
    assert!(
        view_ok.status.success(),
        "{}",
        String::from_utf8_lossy(&view_ok.stderr)
    );
    let vlog = std::fs::read_to_string(&viewer_log).unwrap();
    assert!(
        vlog.contains("agent= "),
        "HEY_COMPUTER_AGENT_TURN must be stripped: {vlog}"
    );
    assert!(vlog.contains("--turn-id 10"), "{vlog}");
    assert!(
        std::fs::read_to_string(&notify_log)
            .unwrap_or_default()
            .is_empty(),
        "detached view must not pop an Answer opened notification"
    );

    // 6. Detached view on missing turn or empty failed turn exits 1 cleanly.
    let view_missing = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["view", "--detach", "--turn-id", "999"])
        .output()
        .unwrap();
    assert_eq!(view_missing.status.code(), Some(1));

    let view_empty = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["view", "--detach", "--turn-id", "12"])
        .output()
        .unwrap();
    assert_eq!(view_empty.status.code(), Some(1));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn memory_cli_path_add_show_json_and_edit() {
    use std::os::unix::fs::PermissionsExt;

    let dir = scratch("memory-cli");
    let state = dir.join("state");
    let ro_path = dir.join("readonly.md");
    let rw_path = dir.join("writable/memory.md");
    let config = dir.join("config.toml");

    std::fs::write(&ro_path, "## Base\n- Fixed fact\n").unwrap();
    std::fs::set_permissions(&ro_path, std::fs::Permissions::from_mode(0o400)).unwrap();

    // Create a dummy hey-computer-viewer script so `view --history --detach` logs forwarded flags.
    let viewer_bin_dir = dir.join("bin");
    std::fs::create_dir_all(&viewer_bin_dir).unwrap();
    let viewer_script = viewer_bin_dir.join("hey-computer-viewer");
    let viewer_log = dir.join("viewer-args.log");
    std::fs::write(
        &viewer_script,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n",
            viewer_log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&viewer_script, std::fs::Permissions::from_mode(0o755)).unwrap();

    std::fs::write(
        &config,
        format!(
            "state_dir = {state:?}\n\
             [instructions]\n\
             memory_file = {ro_path:?}\n\
             memory_files = [{rw_path:?}]\n\
             memory_max_chars = 500\n\
             [present]\n\
             viewer = [{viewer_script:?}]\n"
        ),
    )
    .unwrap();

    // 1. `memory path` prints the writable target path.
    let path_out = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["memory", "path"])
        .output()
        .unwrap();
    assert!(
        path_out.status.success(),
        "{}",
        String::from_utf8_lossy(&path_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&path_out.stdout).trim(),
        rw_path.to_string_lossy()
    );

    // 2. `memory add` writes to the target file and ignores daemon NotRunning.
    let add_out = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("--socket")
        .arg(dir.join("nobody.sock"))
        .args(["memory", "add", "-s", "People", "Alice", "likes", "tea"])
        .output()
        .unwrap();
    assert!(
        add_out.status.success(),
        "{}",
        String::from_utf8_lossy(&add_out.stderr)
    );
    let add_stdout = String::from_utf8_lossy(&add_out.stdout);
    assert!(add_stdout.contains("added to"), "{add_stdout}");

    // 3. Re-adding deduplicates cleanly across tiers.
    let dup_out = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("--socket")
        .arg(dir.join("nobody.sock"))
        .args(["memory", "add", "-s", "People", "Alice likes tea"])
        .output()
        .unwrap();
    assert!(dup_out.status.success());
    assert!(
        String::from_utf8_lossy(&dup_out.stdout).contains("already in memory"),
        "{}",
        String::from_utf8_lossy(&dup_out.stdout)
    );

    // 4. `memory show --json` emits read-only + mutable split and exact counts.
    let show_out = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["memory", "show", "--json"])
        .output()
        .unwrap();
    assert!(
        show_out.status.success(),
        "{}",
        String::from_utf8_lossy(&show_out.stderr)
    );
    let snap: serde_json::Value = serde_json::from_slice(&show_out.stdout).unwrap();
    assert_eq!(snap["target_file"], rw_path.to_string_lossy().as_ref());
    assert_eq!(snap["target_content"], "## People\n- Alice likes tea");
    assert_eq!(snap["read_only"].as_array().unwrap().len(), 1);
    assert_eq!(snap["max_chars"], 500);
    assert!(
        snap["combined_used_chars"].as_u64().unwrap() > snap["target_used_chars"].as_u64().unwrap()
    );

    // Text `memory show` also runs cleanly.
    let show_text = hc_command()
        .arg("--config")
        .arg(&config)
        .args(["memory", "show"])
        .output()
        .unwrap();
    assert!(show_text.status.success());
    let show_stdout = String::from_utf8_lossy(&show_text.stdout);
    assert!(show_stdout.contains("Memory:"), "{show_stdout}");

    // 5. `memory edit` invokes $EDITOR, enforces 0600, and reloads cleanly.
    let editor_script = dir.join("edit.sh");
    std::fs::write(
        &editor_script,
        "#!/bin/sh\nprintf '\\n## Notes\\n- Edited\\n' >> \"$1\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&editor_script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let edit_out = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("--socket")
        .arg(dir.join("nobody.sock"))
        .env("VISUAL", "")
        .env("EDITOR", &editor_script)
        .args(["memory", "edit"])
        .output()
        .unwrap();
    assert!(
        edit_out.status.success(),
        "{}",
        String::from_utf8_lossy(&edit_out.stderr)
    );
    assert!(
        std::fs::read_to_string(&rw_path)
            .unwrap()
            .contains("- Edited")
    );
    assert_eq!(
        std::fs::metadata(&rw_path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // 6. `view --history --detach` forwards `--history` to hey-computer-viewer.
    let view_out = hc_command()
        .arg("--config")
        .arg(&config)
        .env("XDG_RUNTIME_DIR", &dir)
        .args(["view", "--history", "--detach"])
        .output()
        .unwrap();
    assert!(
        view_out.status.success(),
        "{}",
        String::from_utf8_lossy(&view_out.stderr)
    );
    let vlog = std::fs::read_to_string(&viewer_log).unwrap();
    assert!(vlog.contains("--history"), "{vlog}");

    let _ = std::fs::set_permissions(&ro_path, std::fs::Permissions::from_mode(0o600));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn ask_rejects_agent_turn_and_depth_two() {
    let dir = scratch("ask-guards");
    let sock = dir.join("missing.sock");

    // Inside an active agent turn: exit 2 before touching socket, even with `--caller`.
    for args in [
        vec!["ask", "--print", "hello"],
        vec!["ask", "--print", "--caller", "agy", "hello"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_hey-computer"))
            .arg("--socket")
            .arg(&sock)
            .args(&args)
            .env("HEY_COMPUTER_AGENT_TURN", "1")
            .env_remove("HEY_COMPUTER_DEPTH")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "args={args:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("refusing recursive"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // At depth >= 2: exit 2 even when `--caller` is set.
    let out_depth = Command::new(env!("CARGO_BIN_EXE_hey-computer"))
        .arg("--socket")
        .arg(&sock)
        .args(["ask", "--caller", "claude", "hello"])
        .env_remove("HEY_COMPUTER_AGENT_TURN")
        .env("HEY_COMPUTER_DEPTH", "2")
        .output()
        .unwrap();
    assert_eq!(out_depth.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out_depth.stderr).contains("depth 2"),
        "{}",
        String::from_utf8_lossy(&out_depth.stderr)
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn projects_and_coding_cli_smoke() {
    let dir = scratch("proj-coding-cli");
    let state = dir.join("state");
    let vault = dir.join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    let config = dir.join("config.toml");
    let sock = dir.join("missing.sock");
    std::fs::write(
        &config,
        format!(
            "state_dir = {:?}\n[instructions]\nvault = {:?}\n",
            state, vault
        ),
    )
    .unwrap();

    let run = |args: &[&str]| {
        hc_command()
            .arg("--config")
            .arg(&config)
            .arg("--socket")
            .arg(&sock)
            .args(args)
            .output()
            .unwrap()
    };

    // Create project.
    let out = run(&[
        "projects", "create", "Alpha", "--slug", "alpha", "--work", "--cli", "claude", "--json",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let created: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(created["summary"]["slug"], "alpha");
    assert_eq!(created["agent"]["preferred_cli"], "claude");

    // List & show.
    let list_out = run(&["projects", "list", "--json"]);
    assert!(list_out.status.success());
    let listed: serde_json::Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["slug"], "alpha");

    // Set pin + routing tag.
    let set_out = run(&[
        "projects",
        "set",
        "alpha",
        "--pin",
        "toggle",
        "--add-routing-tag",
        "rust",
        "--json",
    ]);
    assert!(
        set_out.status.success(),
        "{}",
        String::from_utf8_lossy(&set_out.stderr)
    );
    let updated: serde_json::Value = serde_json::from_slice(&set_out.stdout).unwrap();
    assert_eq!(updated["summary"]["pinned"], true);
    assert_eq!(
        updated["agent"]["routing_tags"],
        serde_json::json!(["rust"])
    );

    // Memory add & show.
    let mem_add = run(&[
        "projects",
        "memory",
        "add",
        "alpha",
        "--section",
        "Notes",
        "Uses",
        "Rust",
    ]);
    assert!(
        mem_add.status.success(),
        "{}",
        String::from_utf8_lossy(&mem_add.stderr)
    );
    let mem_show = run(&["projects", "memory", "show", "alpha", "--json"]);
    assert!(mem_show.status.success());
    let mem_json: serde_json::Value = serde_json::from_slice(&mem_show.stdout).unwrap();
    assert!(
        mem_json["target_content"]
            .as_str()
            .unwrap()
            .contains("Uses Rust")
    );

    // Doctor reports clean.
    let doc_out = run(&["projects", "doctor", "--json"]);
    assert!(doc_out.status.success());
    let doc_json: serde_json::Value = serde_json::from_slice(&doc_out.stdout).unwrap();
    assert_eq!(doc_json["project_count"], 1);
    assert!(doc_json["duplicate_slugs"].as_array().unwrap().is_empty());

    // Rename alpha -> beta.
    let ren_out = run(&["projects", "rename", "alpha", "beta"]);
    assert!(
        ren_out.status.success(),
        "{}",
        String::from_utf8_lossy(&ren_out.stderr)
    );
    let show_beta = run(&["projects", "show", "beta", "--json"]);
    assert!(show_beta.status.success());

    // Coding status offline fallback returns empty JSON array cleanly.
    let coding_status = run(&["coding", "status", "--json"]);
    assert!(
        coding_status.status.success(),
        "{}",
        String::from_utf8_lossy(&coding_status.stderr)
    );
    let sessions: serde_json::Value = serde_json::from_slice(&coding_status.stdout).unwrap();
    assert_eq!(sessions, serde_json::json!([]));

    // `projects switch` requires either <slug> or --clear, and rejects both together.
    let switch_missing = run(&["projects", "switch"]);
    assert!(!switch_missing.status.success());

    let switch_conflict = run(&["projects", "switch", "beta", "--clear"]);
    assert!(!switch_conflict.status.success());
    let conflict_stderr = String::from_utf8_lossy(&switch_conflict.stderr);
    assert!(
        conflict_stderr.contains("--clear") || conflict_stderr.contains("cannot be used with"),
        "expected conflict error: {conflict_stderr}"
    );

    // Offline `projects switch --clear --conversation-id 1 --json` parses and runs cleanly.
    let switch_clear = run(&[
        "projects",
        "switch",
        "--clear",
        "--conversation-id",
        "1",
        "--json",
    ]);
    assert!(
        switch_clear.status.success(),
        "{}",
        String::from_utf8_lossy(&switch_clear.stderr)
    );
    let cleared_json: serde_json::Value = serde_json::from_slice(&switch_clear.stdout).unwrap();
    assert_eq!(cleared_json["conversation_id"], 1);
    assert!(cleared_json["project_slug"].is_null());

    // `coding wait` reports unknown IDs with non-zero exit and returns immediately for idle sessions.
    let wait_missing = run(&["coding", "wait", "cs-does-not-exist", "--poll-secs", "0.2"]);
    assert!(!wait_missing.status.success());
    assert!(
        String::from_utf8_lossy(&wait_missing.stderr).contains("not found"),
        "{}",
        String::from_utf8_lossy(&wait_missing.stderr)
    );

    hey_computer::store::upsert_coding_session(
        &state,
        &hey_computer::store::CodingSessionRecord {
            id: "cs-done-1".to_string(),
            cli: "agy".to_string(),
            conv_id: Some("conv-1".to_string()),
            project_slug: Some("beta".to_string()),
            cwd: "/tmp".to_string(),
            title: "Finished task".to_string(),
            model: String::new(),
            owner: hey_computer::store::CodingSessionOwner::Orchestrator,
            status: hey_computer::store::CodingSessionStatus::Idle,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: 1,
            updated_at_ms: 2,
            handed_off_at_ms: None,
            last_summary: "All checks passed.".to_string(),
            last_error: None,
            parent_turn_id: None,
            pending_question: None,
            last_output_path: None,
            target_host: String::new(),
            sandbox_id: None,
        },
    )
    .unwrap();

    let wait_ok = run(&[
        "coding",
        "wait",
        "cs-done-1",
        "--poll-secs",
        "0.2",
        "--json",
    ]);
    assert!(
        wait_ok.status.success(),
        "{}",
        String::from_utf8_lossy(&wait_ok.stderr)
    );
    let waited: serde_json::Value = serde_json::from_slice(&wait_ok.stdout).unwrap();
    assert_eq!(waited.as_array().map(Vec::len), Some(1));
    assert_eq!(waited[0]["id"], "cs-done-1");
    assert_eq!(waited[0]["status"], "idle");
    assert_eq!(waited[0]["last_summary"], "All checks passed.");

    // Verify `coding status <id>` renders pending_question cleanly when offline/persisted.
    hey_computer::store::upsert_coding_session(
        &state,
        &hey_computer::store::CodingSessionRecord {
            id: "cs-ask-1".to_string(),
            cli: "claude".to_string(),
            conv_id: Some("conv-ask-1".to_string()),
            project_slug: None,
            cwd: "/tmp".to_string(),
            title: "Needs input".to_string(),
            model: String::new(),
            owner: hey_computer::store::CodingSessionOwner::Orchestrator,
            status: hey_computer::store::CodingSessionStatus::NeedsAttention,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: 1,
            updated_at_ms: 3,
            handed_off_at_ms: None,
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: None,
            pending_question: Some(hey_computer::store::CodingPendingQuestion {
                message: "Select target database".to_string(),
                mode: "form".to_string(),
                tool_call_id: Some("tc-1".to_string()),
                questions: vec![hey_computer::store::CodingQuestionItem {
                    key: "question_0".to_string(),
                    custom_key: Some("question_0_custom".to_string()),
                    header: Some("DB".to_string()),
                    question: "Which DB engine?".to_string(),
                    multi_select: false,
                    options: vec![hey_computer::store::CodingQuestionOption {
                        label: "PostgreSQL".to_string(),
                        description: Some("Relational".to_string()),
                    }],
                }],
                requested_schema: None,
            }),
            last_output_path: None,
            target_host: String::new(),
            sandbox_id: None,
        },
    )
    .unwrap();

    let status_q = run(&["coding", "status", "cs-ask-1"]);
    assert!(
        status_q.status.success(),
        "{}",
        String::from_utf8_lossy(&status_q.stderr)
    );
    let status_out = String::from_utf8_lossy(&status_q.stdout);
    assert!(
        status_out.contains("Pending question: Select target database"),
        "{status_out}"
    );
    assert!(
        status_out.contains("[question_0] DB: Which DB engine?"),
        "{status_out}"
    );
    assert!(
        status_out.contains("- PostgreSQL: Relational"),
        "{status_out}"
    );
    assert!(
        status_out.contains("hey-computer coding answer cs-ask-1"),
        "{status_out}"
    );

    // Verify `--decline` and `--cancel` conflict on `coding answer`.
    let bad_answer = run(&["coding", "answer", "cs-ask-1", "--decline", "--cancel"]);
    assert!(!bad_answer.status.success());

    // Verify `hey-computer coding output <id>` reads saved artifacts offline (`--tail`, `--path`, `--json`),
    // reports status-aware errors, and refuses symlinks / path traversal.
    let saved_path = hey_computer::coding::write_coding_output_artifact(
        &state,
        "cs-done-1",
        "# Audit\nFirst line\nSecond line\nThird line",
    )
    .unwrap();
    hey_computer::store::upsert_coding_session(
        &state,
        &hey_computer::store::CodingSessionRecord {
            id: "cs-done-1".to_string(),
            cli: "agy".to_string(),
            conv_id: Some("conv-1".to_string()),
            project_slug: Some("beta".to_string()),
            cwd: "/tmp".to_string(),
            title: "Finished task".to_string(),
            model: String::new(),
            owner: hey_computer::store::CodingSessionOwner::Orchestrator,
            status: hey_computer::store::CodingSessionStatus::Idle,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: 1,
            updated_at_ms: 2,
            handed_off_at_ms: None,
            last_summary: "All checks passed.".to_string(),
            last_error: None,
            parent_turn_id: None,
            pending_question: None,
            last_output_path: Some(saved_path.clone()),
            target_host: String::new(),
            sandbox_id: None,
        },
    )
    .unwrap();

    let out_full = run(&["coding", "output", "cs-done-1"]);
    assert!(
        out_full.status.success(),
        "{}",
        String::from_utf8_lossy(&out_full.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out_full.stdout).trim(),
        "# Audit\nFirst line\nSecond line\nThird line"
    );

    let out_tail = run(&["coding", "output", "cs-done-1", "--tail", "2"]);
    assert!(out_tail.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out_tail.stdout).trim(),
        "Second line\nThird line"
    );

    let out_path = run(&["coding", "output", "cs-done-1", "--path"]);
    assert!(out_path.status.success());
    assert_eq!(String::from_utf8_lossy(&out_path.stdout).trim(), saved_path);

    let out_json = run(&["coding", "output", "cs-done-1", "--tail", "2", "--json"]);
    assert!(out_json.status.success());
    let parsed_out: serde_json::Value = serde_json::from_slice(&out_json.stdout).unwrap();
    assert_eq!(parsed_out["id"], "cs-done-1");
    assert_eq!(parsed_out["status"], "idle");
    assert_eq!(parsed_out["last_output_path"], saved_path);
    assert_eq!(parsed_out["text"], "Second line\nThird line");
    assert_eq!(parsed_out["truncated"], true);

    // Reject path traversal outside `<state_dir>/artifacts/`.
    let outside_file = dir.join("secret.md");
    std::fs::write(&outside_file, "top secret").unwrap();
    hey_computer::store::upsert_coding_session(
        &state,
        &hey_computer::store::CodingSessionRecord {
            id: "cs-escape-1".to_string(),
            cli: "agy".to_string(),
            conv_id: None,
            project_slug: None,
            cwd: "/tmp".to_string(),
            title: "Escape".to_string(),
            model: String::new(),
            owner: hey_computer::store::CodingSessionOwner::Orchestrator,
            status: hey_computer::store::CodingSessionStatus::Idle,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: 1,
            updated_at_ms: 4,
            handed_off_at_ms: None,
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: None,
            pending_question: None,
            last_output_path: Some(outside_file.to_string_lossy().into_owned()),
            target_host: String::new(),
            sandbox_id: None,
        },
    )
    .unwrap();
    let escape_res = run(&["coding", "output", "cs-escape-1"]);
    assert!(!escape_res.status.success());
    assert!(
        String::from_utf8_lossy(&escape_res.stderr).contains("outside artifacts"),
        "{}",
        String::from_utf8_lossy(&escape_res.stderr)
    );

    // Reject symlink inside `<state_dir>/artifacts/`.
    let symlink_art = state.join("artifacts").join("coding-cs-sym-1.md");
    std::os::unix::fs::symlink(&outside_file, &symlink_art).unwrap();
    hey_computer::store::upsert_coding_session(
        &state,
        &hey_computer::store::CodingSessionRecord {
            id: "cs-sym-1".to_string(),
            cli: "agy".to_string(),
            conv_id: None,
            project_slug: None,
            cwd: "/tmp".to_string(),
            title: "Symlink".to_string(),
            model: String::new(),
            owner: hey_computer::store::CodingSessionOwner::Orchestrator,
            status: hey_computer::store::CodingSessionStatus::Idle,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: 1,
            updated_at_ms: 5,
            handed_off_at_ms: None,
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: None,
            pending_question: None,
            last_output_path: Some(symlink_art.to_string_lossy().into_owned()),
            target_host: String::new(),
            sandbox_id: None,
        },
    )
    .unwrap();
    let sym_res = run(&["coding", "output", "cs-sym-1"]);
    assert!(!sym_res.status.success());
    assert!(
        String::from_utf8_lossy(&sym_res.stderr).contains("symlink"),
        "{}",
        String::from_utf8_lossy(&sym_res.stderr)
    );

    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn ask_interrupt_speak_stop_and_positional_cancel_cli() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    // 1. `hey-computer ask --interrupt` without `--reply-to` fails cleanly with exit != 0,
    //    and non-print `ask --interrupt --reply-to 1` against missing daemon emits a notification.
    let (code_bad, stderr_bad, _) = ask("interrupt-no-reply", &["--interrupt", "hello"], b"");
    assert_ne!(code_bad, Some(0));
    assert_eq!(code_bad, Some(2), "{stderr_bad}");
    assert!(stderr_bad.contains("--reply-to"), "{stderr_bad}");

    let (code_notif, stderr_notif, notified) = ask(
        "interrupt-offline",
        &["--interrupt", "--reply-to", "1", "hello"],
        b"",
    );
    assert_eq!(code_notif, Some(1), "{stderr_notif}");
    assert!(notified.contains("Computer is not running"), "{notified}");

    // 2. `hey-computer speak stop` works offline without flipping persisted `speak_enabled`.
    let dir = scratch("speak-stop-cancel");
    let state = dir.join("state");
    let config = dir.join("config.toml");
    let offline_sock = dir.join("offline.sock");
    std::fs::write(&config, format!("state_dir = {state:?}\n")).unwrap();

    let on_out = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("--socket")
        .arg(&offline_sock)
        .args(["speak", "on", "--json"])
        .output()
        .unwrap();
    assert!(on_out.status.success());
    let on_json: serde_json::Value = serde_json::from_slice(&on_out.stdout).unwrap();
    assert_eq!(on_json["enabled"], true);

    let stop_out = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("--socket")
        .arg(&offline_sock)
        .args(["speak", "stop", "--json"])
        .output()
        .unwrap();
    assert!(stop_out.status.success());
    let stop_json: serde_json::Value = serde_json::from_slice(&stop_out.stdout).unwrap();
    assert_eq!(stop_json["enabled"], true);
    assert_eq!(stop_json["speaking"], false);

    let status_out = hc_command()
        .arg("--config")
        .arg(&config)
        .arg("--socket")
        .arg(&offline_sock)
        .args(["speak", "status", "--json"])
        .output()
        .unwrap();
    assert!(status_out.status.success());
    let status_json: serde_json::Value = serde_json::from_slice(&status_out.stdout).unwrap();
    assert_eq!(status_json["enabled"], true);

    // 3. Positional `hey-computer cancel 42` behaves identically to `hey-computer cancel --id 42`.
    let live_sock = dir.join("cancel.sock");
    let listener = UnixListener::bind(&live_sock).unwrap();
    let server = tokio::spawn(async move {
        let mut received = Vec::new();
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            let (read, mut write) = stream.into_split();
            let mut reader = BufReader::new(read);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let req: hey_computer::protocol::Request = serde_json::from_str(line.trim()).unwrap();
            received.push(req);
            write
                .write_all(b"{\"type\":\"cancelled\",\"id\":42}\n")
                .await
                .unwrap();
        }
        received
    });

    for args in [vec!["cancel", "42"], vec!["cancel", "--id", "42"]] {
        let sock_clone = live_sock.clone();
        let args_owned: Vec<String> = args.into_iter().map(String::from).collect();
        let out = tokio::task::spawn_blocking(move || {
            hc_command()
                .arg("--socket")
                .arg(&sock_clone)
                .args(&args_owned)
                .output()
                .unwrap()
        })
        .await
        .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "cancelled request 42"
        );
    }
    let received = server.await.unwrap();
    assert_eq!(
        received,
        vec![
            hey_computer::protocol::Request::Cancel {
                id: Some(42),
                keep_coding: false,
            },
            hey_computer::protocol::Request::Cancel {
                id: Some(42),
                keep_coding: false,
            },
        ]
    );

    let conflict_out = hc_command()
        .arg("--socket")
        .arg(&offline_sock)
        .args(["cancel", "42", "--id", "42"])
        .output()
        .unwrap();
    assert_eq!(conflict_out.status.code(), Some(2));

    std::fs::remove_dir_all(&dir).unwrap();
}
