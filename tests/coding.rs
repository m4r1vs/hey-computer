use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hey_computer::coding::discovery::{
    DiscoveredCodingSession, clean_tmux_pane_title, decode_file_uri, discover_coding_sessions_with,
    extract_claude_jsonl_meta, extract_tmux_pane_id, is_agy_conversation_idle_in,
    is_derived_claude_name, is_interactive_agy_cmdline, merge_managed_sessions, parse_pbtxt_title,
    parse_proc_stat, parse_tmux_panes_output,
};
use hey_computer::coding::driver::{
    AcpCodingDriver, CodingCli, CodingElicitationReply, DriverSpawnConfig, build_agy_command,
    build_agy_command_with_env, build_claude_acp_command, build_claude_acp_command_with_env,
    parse_elicitation_params, resolve_direnv_env_with_bin,
};
use hey_computer::coding::jump::{
    build_resume_shell_command, filter_ghostty_default_clients, hyprland_focus_command,
    hyprland_toggle_special_command, parse_active_special_workspaces, parse_tmux_new_window_result,
    resolve_existing_cwd, validate_session_id,
};
use hey_computer::coding::{CodingManager, DiscoveredSessionStatus, StartCodingSessionParams};
use hey_computer::config::{CodingConfig, History as HistoryConfig};
use hey_computer::policy::Policy;
use hey_computer::store::{
    CodingSessionOwner, CodingSessionRecord, CodingSessionStatus, Store, get_coding_session,
};
use rusqlite::Connection;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hc-coding-test-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).unwrap();
    let mut perms = fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).unwrap();
}

#[test]
fn elicitation_schema_parsing_handles_single_multi_custom_and_numeric_order() {
    let params = serde_json::json!({
        "sessionId": "11111111-2222-3333-4444-555555555555",
        "mode": "form",
        "toolCallId": "tc-ask-1",
        "message": "Please clarify deployment options.",
        "requestedSchema": {
            "type": "object",
            "properties": {
                "question_10": {
                    "type": "string",
                    "title": "Notes",
                    "description": "Any rollout notes?"
                },
                "question_0": {
                    "type": "string",
                    "title": "Database",
                    "description": "Which database engine should we use?",
                    "oneOf": [
                        {"const": "PostgreSQL", "title": "PostgreSQL", "description": "Primary SQL DB"},
                        {"const": "SQLite", "title": "SQLite"}
                    ]
                },
                "question_0_custom": {
                    "type": "string",
                    "title": "Other database"
                },
                "question_1": {
                    "type": "array",
                    "title": "Features",
                    "description": "Select features to enable",
                    "items": {
                        "anyOf": [
                            {"const": "Auth", "title": "Auth", "description": "OAuth2 login"},
                            {"const": "Metrics", "title": "Metrics"}
                        ]
                    }
                },
                "question_1_custom": {
                    "type": "string"
                }
            }
        }
    });

    let parsed = parse_elicitation_params(&params);
    assert_eq!(parsed.message, "Please clarify deployment options.");
    assert_eq!(parsed.mode, "form");
    assert_eq!(parsed.tool_call_id.as_deref(), Some("tc-ask-1"));
    assert!(parsed.requested_schema.is_some());
    assert_eq!(parsed.questions.len(), 3);

    // Numeric ordering: question_0, question_1, question_10 (and *_custom paired, not duplicated).
    assert_eq!(parsed.questions[0].key, "question_0");
    assert_eq!(
        parsed.questions[0].custom_key.as_deref(),
        Some("question_0_custom")
    );
    assert_eq!(parsed.questions[0].header.as_deref(), Some("Database"));
    assert_eq!(
        parsed.questions[0].question,
        "Which database engine should we use?"
    );
    assert!(!parsed.questions[0].multi_select);
    assert_eq!(parsed.questions[0].options.len(), 2);
    assert_eq!(parsed.questions[0].options[0].label, "PostgreSQL");
    assert_eq!(
        parsed.questions[0].options[0].description.as_deref(),
        Some("Primary SQL DB")
    );
    assert_eq!(parsed.questions[0].options[1].label, "SQLite");
    assert_eq!(parsed.questions[0].options[1].description, None);

    assert_eq!(parsed.questions[1].key, "question_1");
    assert_eq!(
        parsed.questions[1].custom_key.as_deref(),
        Some("question_1_custom")
    );
    assert!(parsed.questions[1].multi_select);
    assert_eq!(parsed.questions[1].options.len(), 2);
    assert_eq!(parsed.questions[1].options[0].label, "Auth");
    assert_eq!(parsed.questions[1].options[1].label, "Metrics");

    assert_eq!(parsed.questions[2].key, "question_10");
    assert_eq!(parsed.questions[2].custom_key, None);
    assert!(!parsed.questions[2].multi_select);
}

#[test]
fn driver_commands_enforce_flags_direnv_precedence_and_env_hygiene() {
    let dir = temp_dir("cmd-hygiene");
    let fake_claude = dir.join("fake-claude");
    write_executable(&fake_claude, "#!/bin/sh\nexit 0\n");

    let cfg = DriverSpawnConfig {
        session_id: "cs-deadbeef0001".to_string(),
        cwd: dir.clone(),
        model: Some("opus".to_string()),
        resume_conv_id: Some("11111111-2222-3333-4444-555555555555".to_string()),
        coding_config: CodingConfig {
            claude_bin: fake_claude.to_string_lossy().into_owned(),
            claude_acp_bin: "custom-claude-acp".to_string(),
            ..CodingConfig::default()
        },
        deny_policy: Policy::default(),
    };

    // Malicious/overriding direnv map attempting to re-introduce stripped vars & override depth.
    let mut direnv_map = BTreeMap::new();
    direnv_map.insert("PROJECT_TOOLCHAIN".to_string(), Some("nix-dev".to_string()));
    direnv_map.insert("UNSET_ME".to_string(), None);
    direnv_map.insert("GEMINI_API_KEY".to_string(), Some("leaked".to_string()));
    direnv_map.insert("HEY_COMPUTER_AGENT_TURN".to_string(), Some("1".to_string()));
    direnv_map.insert("HEY_COMPUTER_DEPTH".to_string(), Some("0".to_string()));
    direnv_map.insert(
        "CLAUDE_AGENT_ACP_PROTOCOL".to_string(),
        Some("legacy".to_string()),
    );

    // Agy command: NO --gemini-dir, direnv applied first, strips API key + agent turn env, sets depth & session id.
    let agy_cmd = build_agy_command_with_env(&cfg, Some(&direnv_map));
    let agy_args: Vec<String> = agy_cmd
        .as_std()
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(agy_args, vec!["acp", "--process-per-session"]);
    assert!(!agy_args.iter().any(|a| a.contains("gemini-dir")));
    let agy_envs: HashMap<String, Option<String>> = agy_cmd
        .as_std()
        .get_envs()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.map(|val| val.to_string_lossy().into_owned()),
            )
        })
        .collect();
    assert_eq!(
        agy_envs.get("PROJECT_TOOLCHAIN"),
        Some(&Some("nix-dev".to_string()))
    );
    assert_eq!(agy_envs.get("UNSET_ME"), Some(&None));
    for stripped in [
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "GOOGLE_GEMINI_BASE_URL",
        "HEY_COMPUTER_AGENT_TURN",
        "HEY_COMPUTER_SCHEDULE_ID",
    ] {
        assert_eq!(
            agy_envs.get(stripped),
            Some(&None),
            "agy should strip {stripped} even when present in direnv"
        );
    }
    assert_eq!(
        agy_envs.get("HEY_COMPUTER_DEPTH"),
        Some(&Some("1".to_string()))
    );
    assert_eq!(
        agy_envs.get("HEY_COMPUTER_ORCHESTRATED_SESSION_ID"),
        Some(&Some("cs-deadbeef0001".to_string()))
    );

    // Smoke-check build_agy_command without direnv.
    let plain_agy = build_agy_command(&cfg);
    assert_eq!(plain_agy.as_std().get_program(), "agy");

    // Claude ACP command: spawns claude_acp_bin, sets CLAUDE_AGENT_ACP_PROTOCOL=v1 and CLAUDE_CODE_EXECUTABLE,
    // applies direnv BEFORE stripping CLAUDE_STRIP_ENV and setting guards.
    let claude_cmd = build_claude_acp_command_with_env(&cfg, Some(&direnv_map));
    assert_eq!(claude_cmd.as_std().get_program(), "custom-claude-acp");
    assert_eq!(claude_cmd.as_std().get_args().count(), 0);
    let claude_envs: HashMap<String, Option<String>> = claude_cmd
        .as_std()
        .get_envs()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.map(|val| val.to_string_lossy().into_owned()),
            )
        })
        .collect();
    assert_eq!(
        claude_envs.get("PROJECT_TOOLCHAIN"),
        Some(&Some("nix-dev".to_string()))
    );
    assert_eq!(claude_envs.get("UNSET_ME"), Some(&None));
    assert_eq!(
        claude_envs.get("CLAUDE_AGENT_ACP_PROTOCOL"),
        Some(&Some("v1".to_string()))
    );
    assert_eq!(
        claude_envs.get("CLAUDE_CODE_EXECUTABLE"),
        Some(&Some(fake_claude.to_string_lossy().into_owned()))
    );
    assert_eq!(claude_envs.get("HEY_COMPUTER_AGENT_TURN"), Some(&None));
    assert_eq!(claude_envs.get("HEY_COMPUTER_SCHEDULE_ID"), Some(&None));
    assert_eq!(
        claude_envs.get("HEY_COMPUTER_DEPTH"),
        Some(&Some("1".to_string()))
    );
    assert_eq!(
        claude_envs.get("HEY_COMPUTER_ORCHESTRATED_SESSION_ID"),
        Some(&Some("cs-deadbeef0001".to_string()))
    );

    let plain_claude = build_claude_acp_command(&cfg);
    assert_eq!(plain_claude.as_std().get_program(), "custom-claude-acp");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn claude_jsonl_64kb_tail_read_extracts_titles_and_head_fallback_cwd() {
    let dir = temp_dir("jsonl-tail");
    let jsonl = dir.join("aaaa1111-2222-3333-4444-555555555555.jsonl");

    // Put `cwd` in the first 16 KB, pad > 90 KB so a 64 KB tail seek lands
    // mid-line, and append titles near EOF.
    let mut content = String::new();
    content.push_str(
        r#"{"type":"user","cwd":"/home/mn/Projects/hey-computer","message":{"role":"user","content":"Initial prompt"}}"#,
    );
    content.push('\n');
    let pad_line = format!(
        r#"{{"type":"assistant","message":{{"role":"assistant","content":"{}"}}}}"#,
        "x".repeat(1000)
    );
    for _ in 0..95 {
        content.push_str(&pad_line);
        content.push('\n');
    }
    content.push_str(r#"{"type":"custom-title","customTitle":"Old Custom Name"}"#);
    content.push('\n');
    content.push_str(r#"{"type":"ai-title","aiTitle":"Generated AI Title"}"#);
    content.push('\n');
    content.push_str(r#"{"type":"custom-title","customTitle":"Latest Renamed Title"}"#);
    content.push('\n');
    content.push_str(r#"{"type":"last-prompt","lastPrompt":"Run cargo clippy and check tests"}"#);
    content.push('\n');
    fs::write(&jsonl, &content).unwrap();

    let meta = extract_claude_jsonl_meta(&jsonl);
    assert_eq!(meta.custom_title.as_deref(), Some("Latest Renamed Title"));
    assert_eq!(meta.ai_title.as_deref(), Some("Generated AI Title"));
    assert_eq!(
        meta.last_prompt.as_deref(),
        Some("Run cargo clippy and check tests")
    );
    assert_eq!(meta.cwd.as_deref(), Some("/home/mn/Projects/hey-computer"));

    // Clean tmux pane titles & derived name checks
    assert_eq!(
        clean_tmux_pane_title("✳ Fix login flow").as_deref(),
        Some("Fix login flow")
    );
    assert_eq!(
        clean_tmux_pane_title("⠋ Refactoring router").as_deref(),
        Some("Refactoring router")
    );
    assert_eq!(clean_tmux_pane_title("zsh"), None);
    assert_eq!(clean_tmux_pane_title(".claude-wrapped"), None);
    assert!(is_derived_claude_name("nixconfig-e5", "/home/mn/NixConfig"));
    assert!(!is_derived_claude_name(
        "MR Review !98",
        "/home/mn/NixConfig"
    ));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn proc_stat_field_22_handles_spaces_and_parentheses_in_comm() {
    // Field 1: pid = 4242
    // Field 2: comm = "(my (weird) proc name)"
    // Field 3: state = S
    // Field 4: ppid = 1337
    // Fields 5..=21: 17 integers
    // Field 22: starttime = 987654321
    let stat = "4242 (my (weird) proc name) S 1337 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 987654321 23 24";
    let parsed = parse_proc_stat(stat).expect("should parse stat");
    assert_eq!(parsed.ppid, 1337);
    assert_eq!(parsed.starttime, 987654321);
}

#[test]
fn file_uri_percent_decoding_and_pbtxt_title_unescaping() {
    assert_eq!(
        decode_file_uri("file:///home/mn/Documents/Marius'%20Remote%20Vault"),
        "/home/mn/Documents/Marius' Remote Vault"
    );
    assert_eq!(
        decode_file_uri("file://localhost/tmp/caf%C3%A9%20dir"),
        "/tmp/café dir"
    );

    assert_eq!(
        parse_pbtxt_title(r#"title:"GTK App Refinements and \"Quotes\" \\path""#).as_deref(),
        Some(r#"GTK App Refinements and "Quotes" \path"#)
    );
    assert_eq!(
        parse_pbtxt_title(r#"title:"Caf\303\251 Plan""#).as_deref(),
        Some("Café Plan")
    );
    assert_eq!(parse_pbtxt_title("other: 123\n"), None);
}

#[test]
fn tmux_parsing_and_benign_no_current_client_handling() {
    let raw = "$0\x1fmain:work\x1f1\x1f@11\x1f2\x1fdev.api:1\x1f%11\x1f4567\x1f.claude-wrapped\x1f/home/mn/Projects/meetovo\x1f✳ Review MR !98\n";
    let panes = parse_tmux_panes_output(raw);
    assert_eq!(panes.len(), 1);
    assert_eq!(panes[0].session_id, "$0");
    assert_eq!(panes[0].session_name, "main:work");
    assert!(panes[0].session_attached);
    assert_eq!(panes[0].window_id, "@11");
    assert_eq!(panes[0].window_index, 2);
    assert_eq!(panes[0].window_name, "dev.api:1");
    assert_eq!(panes[0].pane_id, "%11");
    assert_eq!(panes[0].pane_pid, 4567);
    assert_eq!(panes[0].pane_current_command, ".claude-wrapped");
    assert_eq!(extract_tmux_pane_id("0:@11.%11").as_deref(), Some("%11"));

    // Benign exit code 1 with `no current client` stderr when stdout has valid @wid\x1f%pid
    let ok = parse_tmux_new_window_result(Some(1), "@19\x1f%42\n", "no current client\n")
        .expect("benign no current client should succeed");
    assert_eq!(ok, ("@19".to_string(), "%42".to_string()));

    // Real failure when stdout has no coordinates
    assert!(parse_tmux_new_window_result(Some(1), "", "can't find session: main\n").is_err());
}

#[test]
fn hyprland_lua_dispatchers_and_exact_ghostty_default_matching() {
    assert_eq!(
        hyprland_focus_command("0x55a1b2c3"),
        "hl.dsp.focus({ window = 'address:0x55a1b2c3' })"
    );
    assert_eq!(
        hyprland_focus_command("address:0x55a1b2c3"),
        "hl.dsp.focus({ window = 'address:0x55a1b2c3' })"
    );
    assert_eq!(
        hyprland_toggle_special_command("special:hey_computer"),
        "hl.dsp.workspace.toggle_special('hey_computer')"
    );

    let monitors_json = r#"[
        {"name":"DP-1","focused":false,"specialWorkspace":{"name":"special:scratch"}},
        {"name":"DP-2","focused":true,"specialWorkspace":{"name":"special:hey_computer"}}
    ]"#;
    assert_eq!(
        parse_active_special_workspaces(monitors_json),
        vec!["hey_computer".to_string(), "scratch".to_string()]
    );

    let clients_json = r#"[
        {"address":"0x111","class":"ghostty.spotify_player","pid":1001,"workspace":{"name":"1"}},
        {"address":"0x222","class":"ghostty.default","pid":1002,"workspace":{"name":"2"}},
        {"address":"0x333","class":"firefox","pid":1003,"workspace":{"name":"3"}}
    ]"#;
    let ghostties = filter_ghostty_default_clients(clients_json);
    assert_eq!(ghostties.len(), 1);
    assert_eq!(ghostties[0].address, "0x222");
    assert_eq!(ghostties[0].class, "ghostty.default");
}

#[test]
fn session_id_validation_and_resume_shell_commands() {
    assert!(validate_session_id("11111111-2222-3333-4444-555555555555").is_ok());
    assert!(validate_session_id("1f4fc63a").is_ok());

    for bad in [
        "short",
        "-leading-dash",
        "1f4fc63a; rm -rf /",
        "$(whoami)",
        "1f4fc63a\nid",
        "zzzzzzzz",
        &"a".repeat(65),
    ] {
        assert!(
            validate_session_id(bad).is_err(),
            "expected `{bad}` to fail"
        );
    }

    let claude_cmd = build_resume_shell_command(
        CodingCli::Claude,
        "11111111-2222-3333-4444-555555555555",
        false,
        None,
    )
    .unwrap();
    assert!(claude_cmd.contains("direnv export zsh"));
    assert!(claude_cmd.contains("claude --resume 11111111-2222-3333-4444-555555555555"));
    assert!(claude_cmd.ends_with("exec zsh -i"));

    let bg_cmd = build_resume_shell_command(CodingCli::Claude, "1f4fc63a", true, None).unwrap();
    assert!(bg_cmd.contains("claude attach 1f4fc63a"));

    let agy_cmd = build_resume_shell_command(
        CodingCli::Agy,
        "aaaa1111-2222-3333-4444-555555555555",
        false,
        None,
    )
    .unwrap();
    assert!(agy_cmd.contains("agy --resume aaaa1111-2222-3333-4444-555555555555"));

    // Missing cwd walks up to existing parent
    let dir = temp_dir("cwd-fallback");
    let missing = dir.join("deleted-wt").join("nested");
    let (resolved, fell_back) = resolve_existing_cwd(missing.to_str().unwrap());
    assert!(fell_back);
    assert_eq!(resolved, dir);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn discovery_filters_subagents_corroborates_agy_locks_and_merges_managed_state() {
    let root = temp_dir("discovery-e2e");
    let claude_dir = root.join("claude");
    let agy_dir = root.join("gemini").join("antigravity-cli");
    let proc_dir = root.join("proc");
    fs::create_dir_all(claude_dir.join("projects/-home-mn-repo/subagents")).unwrap();
    fs::create_dir_all(agy_dir.join("annotations")).unwrap();
    fs::create_dir_all(agy_dir.join("presence")).unwrap();
    fs::create_dir_all(&proc_dir).unwrap();

    // Depth-2 Claude JSONL + nested depth-3 subagent JSONL (must be ignored!)
    fs::write(
        claude_dir.join("projects/-home-mn-repo/aaaa1111-1111-1111-1111-111111111111.jsonl"),
        "{\"type\":\"custom-title\",\"customTitle\":\"Main Claude Task\",\"cwd\":\"/home/mn/repo\"}\n",
    )
    .unwrap();
    fs::write(
        claude_dir
            .join("projects/-home-mn-repo/subagents/bbbb2222-2222-2222-2222-222222222222.jsonl"),
        "{\"type\":\"custom-title\",\"customTitle\":\"Subagent Must Be Ignored\",\"cwd\":\"/home/mn/repo\"}\n",
    )
    .unwrap();

    // Antigravity SQLite DB with:
    // - 1 stale RUNNING row (no presence lock -> MUST be Stopped!)
    // - 1 subagent row (parent_conversation_id != '' -> MUST be excluded!)
    let db_path = agy_dir.join("conversation_summaries.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE conversation_summaries (
            conversation_id text PRIMARY KEY,
            title text NOT NULL DEFAULT '',
            preview text NOT NULL DEFAULT '',
            last_modified_time datetime NOT NULL,
            workspace_uris text NOT NULL,
            status text NOT NULL DEFAULT '',
            parent_conversation_id text NOT NULL DEFAULT '',
            not_fully_idle numeric NOT NULL DEFAULT 0,
            app_data_dir text NOT NULL DEFAULT ''
        );
        INSERT INTO conversation_summaries VALUES
            ('cccc3333-3333-3333-3333-333333333333', 'DB Title', 'Preview', '2026-12-02 10:00:00+00:00',
             '[\"file:///home/mn/My%20Repo\"]', 'CASCADE_RUN_STATUS_RUNNING', '', 1, 'antigravity-cli'),
            ('dddd4444-4444-4444-4444-444444444444', 'Subagent Row', 'Sub', '2026-12-02 10:05:00+00:00',
             '[\"file:///home/mn/My%20Repo\"]', 'CASCADE_RUN_STATUS_RUNNING', 'cccc3333-3333-3333-3333-333333333333', 0, 'antigravity-cli');",
    )
    .unwrap();
    drop(conn);

    // Custom `.pbtxt` title overrides DB title
    fs::write(
        agy_dir.join("annotations/cccc3333-3333-3333-3333-333333333333.pbtxt"),
        "title:\"Renamed Agy Session\"\n",
    )
    .unwrap();

    // Live orchestrated driver process in `/proc` for `cs-managed01` (only `cs-managed01` is attached)
    let live_pid_dir = proc_dir.join("4242");
    fs::create_dir_all(&live_pid_dir).unwrap();
    fs::write(live_pid_dir.join("cmdline"), b"claude\0-p\0").unwrap();
    fs::write(
        live_pid_dir.join("environ"),
        b"PATH=/usr/bin\0HEY_COMPUTER_ORCHESTRATED_SESSION_ID=cs-managed01\0",
    )
    .unwrap();

    // Managed records:
    // - `cs-managed01`: actively running under orchestrator with live driver in `/proc`
    // - `cs-orphan02`: stale `Running` DB row for the stopped Agy session with NO live driver
    let managed = vec![
        CodingSessionRecord {
            id: "cs-managed01".to_string(),
            cli: "claude".to_string(),
            conv_id: Some("aaaa1111-1111-1111-1111-111111111111".to_string()),
            project_slug: Some("meetovo-mcp".to_string()),
            cwd: "/home/mn/repo".to_string(),
            title: "Main Claude Task".to_string(),
            model: String::new(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Running,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: 1_700_000_000_000,
            updated_at_ms: 1_700_000_001_000,
            handed_off_at_ms: None,
            last_summary: "Investigating MR !98".to_string(),
            last_error: None,
            parent_turn_id: None,
            pending_question: None,
            last_output_path: None,
        },
        CodingSessionRecord {
            id: "cs-orphan02".to_string(),
            cli: "agy".to_string(),
            conv_id: Some("cccc3333-3333-3333-3333-333333333333".to_string()),
            project_slug: None,
            cwd: "/home/mn/My Repo".to_string(),
            title: "Stale Orphan Agy".to_string(),
            model: String::new(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Running,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: 1_700_000_000_000,
            updated_at_ms: 1_700_000_000_500,
            handed_off_at_ms: None,
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: None,
            pending_question: None,
            last_output_path: None,
        },
    ];

    let results =
        discover_coding_sessions_with(&claude_dir, &agy_dir, &proc_dir, &[], &managed, 50, None)
            .unwrap();

    // Exactly 2 sessions (subagents excluded from both Claude and Agy)
    assert_eq!(results.len(), 2);
    // Live orchestrated Claude session pinned first
    assert_eq!(results[0].cli, CodingCli::Claude);
    assert_eq!(
        results[0].session_id,
        "aaaa1111-1111-1111-1111-111111111111"
    );
    assert!(results[0].is_live);
    assert_eq!(results[0].status, DiscoveredSessionStatus::Running);
    assert_eq!(results[0].project_slug.as_deref(), Some("meetovo-mcp"));
    assert_eq!(
        results[0].managed.as_ref().map(|m| m.id.as_str()),
        Some("cs-managed01")
    );

    // Stale Agy RUNNING row (both Agy DB and orphan managed DB row) corroborated as Stopped!
    assert_eq!(results[1].cli, CodingCli::Agy);
    assert_eq!(
        results[1].session_id,
        "cccc3333-3333-3333-3333-333333333333"
    );
    assert!(!results[1].is_live);
    assert_eq!(results[1].status, DiscoveredSessionStatus::Stopped);
    assert_eq!(
        results[1].managed.as_ref().map(|m| m.status),
        Some(CodingSessionStatus::Idle)
    );
    assert_eq!(results[1].title, "Renamed Agy Session");
    assert_eq!(results[1].cwd, "/home/mn/My Repo");

    // Interactive agy cmdline filter excludes `agy acp` and external `--gemini-dir`
    let def_gem = PathBuf::from("/home/mn/.gemini");
    assert!(is_interactive_agy_cmdline(
        &["agy".into(), "--resume".into(), "abc".into()],
        Some(&def_gem)
    ));
    assert!(!is_interactive_agy_cmdline(
        &["agy".into(), "acp".into(), "--process-per-session".into()],
        Some(&def_gem)
    ));
    assert!(!is_interactive_agy_cmdline(
        &[
            "agy".into(),
            "--gemini-dir".into(),
            "/tmp/other-gemini".into()
        ],
        Some(&def_gem)
    ));

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn agy_acp_driver_handshake_prompt_resume_and_close_with_mock_script() {
    let dir = temp_dir("agy-mock");
    let log_file = dir.join("methods.log");
    let mock_bin = dir.join("mock-agy.sh");

    let script = format!(
        r#"#!/bin/sh
LOG="{log}"
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      echo "initialize" >> "$LOG"
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      echo "session/new" >> "$LOG"
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"aaaa1111-2222-3333-4444-555555555555"}}}}\n' "$id"
      ;;
    *'"method":"session/resume"'*)
      echo "session/resume" >> "$LOG"
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"aaaa1111-2222-3333-4444-555555555555"}}}}\n' "$id"
      ;;
    *'"method":"session/set_model"'*)
      echo "session/set_model" >> "$LOG"
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      echo "session/prompt" >> "$LOG"
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"aaaa1111-2222-3333-4444-555555555555","update":{{"sessionUpdate":"session_info_update","title":"Mock Agy Title"}}}}}}\n'
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"aaaa1111-2222-3333-4444-555555555555","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"Fixed the bug."}}}}}}}}\n'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
      ;;
    *'"method":"session/close"'*)
      echo "session/close" >> "$LOG"
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
        log = log_file.display()
    );
    write_executable(&mock_bin, &script);

    let coding_cfg = CodingConfig {
        agy_bin: mock_bin.to_string_lossy().into_owned(),
        ..CodingConfig::default()
    };

    // New session with explicit model
    let mut driver = AcpCodingDriver::spawn(
        CodingCli::Agy,
        DriverSpawnConfig {
            session_id: "cs-agy01".to_string(),
            cwd: dir.clone(),
            model: Some("gemini-3-pro".to_string()),
            resume_conv_id: None,
            coding_config: coding_cfg.clone(),
            deny_policy: Policy::default(),
        },
    )
    .await
    .unwrap();
    assert_eq!(driver.conv_id(), "aaaa1111-2222-3333-4444-555555555555");

    let out = driver.send_turn("Fix it", None, None).await.unwrap();
    assert_eq!(out.text, "Fixed the bug.");
    assert_eq!(out.title.as_deref(), Some("Mock Agy Title"));
    assert_eq!(out.stop_reason.as_deref(), Some("end_turn"));
    driver.close().await;

    // Resume session MUST re-apply session/set_model!
    let driver2 = AcpCodingDriver::spawn(
        CodingCli::Agy,
        DriverSpawnConfig {
            session_id: "cs-agy01".to_string(),
            cwd: dir.clone(),
            model: Some("gemini-3-pro".to_string()),
            resume_conv_id: Some("aaaa1111-2222-3333-4444-555555555555".to_string()),
            coding_config: coding_cfg,
            deny_policy: Policy::default(),
        },
    )
    .await
    .unwrap();
    driver2.close().await;

    let methods = fs::read_to_string(&log_file).unwrap();
    let lines: Vec<&str> = methods.lines().collect();
    assert_eq!(
        lines,
        vec![
            "initialize",
            "session/new",
            "session/set_model",
            "session/prompt",
            "session/close",
            "initialize",
            "session/resume",
            "session/set_model",
            "session/close",
        ]
    );

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn claude_driver_and_coding_manager_round_trip_with_mock_script() {
    let dir = temp_dir("claude-mgr");
    let state_dir = dir.join("state");
    fs::create_dir_all(&state_dir).unwrap();
    let project_dir = state_dir.join("projects").join("demo-proj");
    fs::create_dir_all(&project_dir).unwrap();

    let mock_acp = dir.join("mock-claude-acp.sh");
    let script = r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"99999999-aaaa-bbbb-cccc-dddddddddddd","modes":{"currentModeId":"default"}}}\n' "$id"
      ;;
    *'"method":"session/set_mode"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"99999999-aaaa-bbbb-cccc-dddddddddddd","update":{"sessionUpdate":"session_info_update","title":"Claude ACP AI Title"}}}\n'
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"99999999-aaaa-bbbb-cccc-dddddddddddd","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Implemented feature and tests pass."}}}}\n'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0
      ;;
  esac
done
"#;
    write_executable(&mock_acp, script);

    let coding_cfg = CodingConfig {
        claude_acp_bin: mock_acp.to_string_lossy().into_owned(),
        direnv: false,
        ..CodingConfig::default()
    };

    // Direct driver test
    let mut driver = AcpCodingDriver::spawn(
        CodingCli::Claude,
        DriverSpawnConfig {
            session_id: "cs-direct".to_string(),
            cwd: dir.clone(),
            model: None,
            resume_conv_id: None,
            coding_config: coding_cfg.clone(),
            deny_policy: Policy::default(),
        },
    )
    .await
    .unwrap();
    let out = driver.send_turn("Do work", None, None).await.unwrap();
    assert_eq!(
        out.conv_id.as_deref(),
        Some("99999999-aaaa-bbbb-cccc-dddddddddddd")
    );
    assert_eq!(out.text, "Implemented feature and tests pass.");
    assert_eq!(out.title.as_deref(), Some("Claude ACP AI Title"));
    assert!(!out.is_error);
    driver.close().await;

    // CodingManager start_session + async completion + AI title + project memory.md append + stop
    let (store, _) = Store::open(&state_dir, &HistoryConfig::default()).unwrap();
    let mgr = Arc::new(CodingManager::new(
        store,
        coding_cfg,
        state_dir.clone(),
        PathBuf::new(),
        6000,
        Policy::default(),
    ));

    let started = mgr
        .start_session(StartCodingSessionParams {
            cli: Some(CodingCli::Claude),
            cwd: dir.clone(),
            prompt: "Build feature".to_string(),
            project_slug: Some("demo-proj".to_string()),
            title: Some("Demo Task".to_string()),
            model: None,
            parent_turn_id: None,
        })
        .await
        .unwrap();
    assert_eq!(started.status, CodingSessionStatus::Running);
    assert_eq!(
        started.conv_id.as_deref(),
        Some("99999999-aaaa-bbbb-cccc-dddddddddddd")
    );

    // Wait briefly for the async turn to finish and flush to SQLite.
    let mut final_rec = None;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if let Some(rec) = get_coding_session(&state_dir, &started.id).unwrap()
            && rec.status == CodingSessionStatus::Idle
        {
            final_rec = Some(rec);
            break;
        }
    }
    let rec = final_rec.expect("session should reach Idle");
    assert_eq!(
        rec.conv_id.as_deref(),
        Some("99999999-aaaa-bbbb-cccc-dddddddddddd")
    );
    assert_eq!(rec.title, "Claude ACP AI Title");
    assert_eq!(rec.last_summary, "Implemented feature and tests pass.");

    // Project memory.md should have received the concise progress note.
    let mem = fs::read_to_string(project_dir.join("memory.md")).unwrap();
    assert!(mem.contains("## Coding Sessions"));
    assert!(mem.contains("Implemented feature and tests pass."));

    let status_json = mgr.status(Some(&started.id)).await.unwrap();
    assert_eq!(status_json["driver_attached"], true);
    assert_eq!(status_json["status"], "idle");

    let stopped = mgr.stop(&started.id).await.unwrap();
    assert_eq!(stopped.status, CodingSessionStatus::Exited);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn merge_managed_sessions_downgrades_running_when_driver_not_attached() {
    let mut sessions = vec![DiscoveredCodingSession {
        cli: CodingCli::Agy,
        session_id: "11111111-2222-3333-4444-555555555555".to_string(),
        title: "Discovered Stopped Agy".to_string(),
        cwd: "/tmp/repo".to_string(),
        status: DiscoveredSessionStatus::Stopped,
        is_live: false,
        is_background_job: false,
        bg_job_id: None,
        pid: None,
        tmux_session_id: None,
        tmux_session_name: None,
        tmux_window_id: None,
        tmux_window_name: None,
        tmux_pane_id: None,
        updated_at_ms: 1_700_000_000_000,
        project_slug: None,
        managed: None,
    }];

    let managed = vec![
        CodingSessionRecord {
            id: "cs-stale-matched".to_string(),
            cli: "agy".to_string(),
            conv_id: Some("11111111-2222-3333-4444-555555555555".to_string()),
            project_slug: None,
            cwd: "/tmp/repo".to_string(),
            title: "Stale Matched".to_string(),
            model: String::new(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Running,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: 1_700_000_000_000,
            updated_at_ms: 1_700_000_001_000,
            handed_off_at_ms: None,
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: None,
            pending_question: None,
            last_output_path: None,
        },
        CodingSessionRecord {
            id: "cs-stale-unmatched".to_string(),
            cli: "agy".to_string(),
            conv_id: None,
            project_slug: None,
            cwd: "/tmp/repo".to_string(),
            title: "Stale Unmatched".to_string(),
            model: String::new(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Spawning,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: 1_700_000_000_000,
            updated_at_ms: 1_700_000_002_000,
            handed_off_at_ms: None,
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: None,
            pending_question: None,
            last_output_path: None,
        },
    ];

    // With empty `live_ids` (`driver_attached = false`), neither entry may report `Running` or `is_live = true`.
    let no_live = HashSet::new();
    merge_managed_sessions(&mut sessions, &managed, &no_live);
    assert_eq!(sessions.len(), 2);
    assert!(!sessions[0].is_live);
    assert_eq!(sessions[0].status, DiscoveredSessionStatus::Stopped);
    assert_eq!(
        sessions[0].managed.as_ref().map(|m| m.status),
        Some(CodingSessionStatus::Idle)
    );
    assert!(!sessions[1].is_live);
    assert_eq!(sessions[1].status, DiscoveredSessionStatus::Stopped);
    assert_eq!(
        sessions[1].managed.as_ref().map(|m| m.status),
        Some(CodingSessionStatus::Exited)
    );

    // When `live_ids` confirms `cs-stale-matched` is attached, it reports `Running` + `is_live = true`.
    let mut one_live = HashSet::new();
    one_live.insert("cs-stale-matched".to_string());
    let mut sessions_live = vec![DiscoveredCodingSession {
        cli: CodingCli::Agy,
        session_id: "11111111-2222-3333-4444-555555555555".to_string(),
        title: "Discovered Stopped Agy".to_string(),
        cwd: "/tmp/repo".to_string(),
        status: DiscoveredSessionStatus::Stopped,
        is_live: false,
        is_background_job: false,
        bg_job_id: None,
        pid: None,
        tmux_session_id: None,
        tmux_session_name: None,
        tmux_window_id: None,
        tmux_window_name: None,
        tmux_pane_id: None,
        updated_at_ms: 1_700_000_000_000,
        project_slug: None,
        managed: None,
    }];
    merge_managed_sessions(&mut sessions_live, &managed[..1], &one_live);
    assert!(sessions_live[0].is_live);
    assert_eq!(sessions_live[0].status, DiscoveredSessionStatus::Running);
    assert_eq!(
        sessions_live[0].managed.as_ref().map(|m| m.status),
        Some(CodingSessionStatus::Running)
    );
}

#[tokio::test]
async fn shutdown_all_while_turn_running_transitions_status_out_of_running() {
    let dir = temp_dir("shutdown-running");
    let state_dir = dir.join("state");
    fs::create_dir_all(&state_dir).unwrap();

    // Mock agy that initializes + creates session (`conv_id` known), then hangs on `session/prompt`
    // until `session/cancel` / `session/close` / EOF.
    let mock_agy = dir.join("mock-agy-hang.sh");
    write_executable(
        &mock_agy,
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/new"'* | *'"method":"session/resume"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"aaaa1111-2222-3333-4444-555555555555"}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      prompt_id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      ;;
    *'"method":"session/cancel"'*)
      if [ -n "${prompt_id:-}" ]; then
        printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"cancelled"}}\n' "$prompt_id"
        prompt_id=""
      fi
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
    );

    // Mock claude ACP that initializes + creates session, then hangs on `session/prompt`
    // until `session/cancel` / `session/close`.
    let mock_claude = dir.join("mock-claude-acp-hang.sh");
    write_executable(
        &mock_claude,
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"bbbb1111-2222-3333-4444-555555555555","modes":{"currentModeId":"auto"}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      prompt_id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      ;;
    *'"method":"session/cancel"'*)
      if [ -n "${prompt_id:-}" ]; then
        printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"cancelled"}}\n' "$prompt_id"
        prompt_id=""
      fi
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
    );

    let coding_cfg = CodingConfig {
        agy_bin: mock_agy.to_string_lossy().into_owned(),
        claude_acp_bin: mock_claude.to_string_lossy().into_owned(),
        direnv: false,
        ..CodingConfig::default()
    };

    let (store, _) = Store::open(&state_dir, &HistoryConfig::default()).unwrap();
    let mgr = Arc::new(CodingManager::new(
        store,
        coding_cfg.clone(),
        state_dir.clone(),
        PathBuf::new(),
        6000,
        Policy::default(),
    ));

    let agy_started = mgr
        .start_session(StartCodingSessionParams {
            cli: Some(CodingCli::Agy),
            cwd: dir.clone(),
            prompt: "Run long agy task".to_string(),
            project_slug: None,
            title: Some("Running Agy".to_string()),
            model: None,
            parent_turn_id: None,
        })
        .await
        .unwrap();
    assert_eq!(agy_started.status, CodingSessionStatus::Running);
    assert_eq!(
        agy_started.conv_id.as_deref(),
        Some("aaaa1111-2222-3333-4444-555555555555")
    );

    let claude_started = mgr
        .start_session(StartCodingSessionParams {
            cli: Some(CodingCli::Claude),
            cwd: dir.clone(),
            prompt: "Run long claude task".to_string(),
            project_slug: None,
            title: Some("Running Claude".to_string()),
            model: None,
            parent_turn_id: None,
        })
        .await
        .unwrap();
    assert_eq!(claude_started.status, CodingSessionStatus::Running);
    assert_eq!(
        claude_started.conv_id.as_deref(),
        Some("bbbb1111-2222-3333-4444-555555555555")
    );

    let agy_status_before = mgr.status(Some(&agy_started.id)).await.unwrap();
    assert_eq!(agy_status_before["driver_attached"], true);

    // Shut down manager while both turns are still Running.
    mgr.shutdown_all().await;

    let agy_after = get_coding_session(&state_dir, &agy_started.id)
        .unwrap()
        .unwrap();
    assert_eq!(agy_after.status, CodingSessionStatus::Idle);

    let claude_after = get_coding_session(&state_dir, &claude_started.id)
        .unwrap()
        .unwrap();
    assert_eq!(claude_after.status, CodingSessionStatus::Idle);

    let agy_status_after = mgr.status(Some(&agy_started.id)).await.unwrap();
    assert_eq!(agy_status_after["driver_attached"], false);

    // Even if a DB row were stranded at `Running` with NO live driver attached,
    // `send_turn` must recover via resume instead of failing with `busy (running)`.
    let mock_agy_ok = dir.join("mock-agy-ok.sh");
    write_executable(
        &mock_agy_ok,
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/resume"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"aaaa1111-2222-3333-4444-555555555555"}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"aaaa1111-2222-3333-4444-555555555555","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Recovered reply."}}}}\n'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
    );
    let conn = Connection::open(state_dir.join("history.db")).unwrap();
    conn.execute(
        "UPDATE coding_sessions SET status = 'running' WHERE id = ?1",
        [&agy_started.id],
    )
    .unwrap();
    drop(conn);

    let (store2, _) = Store::open(&state_dir, &HistoryConfig::default()).unwrap();
    // Wait: simulate an un-reconciled stale DB row on a live manager with no handle in `sessions`.
    let conn = Connection::open(state_dir.join("history.db")).unwrap();
    conn.execute(
        "UPDATE coding_sessions SET status = 'running' WHERE id = ?1",
        [&agy_started.id],
    )
    .unwrap();
    drop(conn);

    let mgr2 = Arc::new(CodingManager::new(
        store2,
        CodingConfig {
            agy_bin: mock_agy_ok.to_string_lossy().into_owned(),
            ..coding_cfg
        },
        state_dir.clone(),
        PathBuf::new(),
        6000,
        Policy::default(),
    ));
    let resumed = mgr2
        .send_turn(&agy_started.id, "Continue work".to_string())
        .await
        .expect("send_turn should recover unattached Running row via resume");
    assert_eq!(resumed.status, CodingSessionStatus::Running);

    let mut settled = None;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if let Some(rec) = get_coding_session(&state_dir, &agy_started.id).unwrap()
            && rec.status == CodingSessionStatus::Idle
        {
            settled = Some(rec);
            break;
        }
    }
    let settled = settled.expect("recovered session should finish at Idle");
    assert_eq!(settled.last_summary, "Recovered reply.");
    mgr2.shutdown_all().await;

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn agy_idle_watchdog_synthesizes_completion_and_handles_child_exit() {
    let dir = temp_dir("agy-watchdog");
    let agy_dir = dir.join("gemini").join("antigravity-cli");
    fs::create_dir_all(&agy_dir).unwrap();
    let db_path = agy_dir.join("conversation_summaries.db");

    let conv_id = "dddd1111-2222-3333-4444-555555555555";
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE conversation_summaries (
            conversation_id text PRIMARY KEY,
            status text NOT NULL DEFAULT '',
            not_fully_idle numeric NOT NULL DEFAULT 0
        );
        INSERT INTO conversation_summaries VALUES
            ('dddd1111-2222-3333-4444-555555555555', 'CASCADE_RUN_STATUS_RUNNING', 1);",
    )
    .unwrap();
    drop(conn);

    assert_eq!(is_agy_conversation_idle_in(&agy_dir, conv_id), Some(false));
    assert_eq!(is_agy_conversation_idle_in(&agy_dir, "missing-id"), None);

    // Mock agy that emits updates on `session/prompt` and then drops the final JSON-RPC reply.
    let mock_drop = dir.join("mock-agy-drop.sh");
    write_executable(
        &mock_drop,
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"dddd1111-2222-3333-4444-555555555555"}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"dddd1111-2222-3333-4444-555555555555","update":{"sessionUpdate":"session_info_update","title":"Dropped Reply Title"}}}\n'
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"dddd1111-2222-3333-4444-555555555555","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Partial text before drop"}}}}\n'
      # Intentionally drop the JSON-RPC reply to session/prompt!
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
    );

    let mut driver = AcpCodingDriver::spawn(
        CodingCli::Agy,
        DriverSpawnConfig {
            session_id: "cs-watch01".to_string(),
            cwd: dir.clone(),
            model: None,
            resume_conv_id: None,
            coding_config: CodingConfig {
                agy_bin: mock_drop.to_string_lossy().into_owned(),
                direnv: false,
                ..CodingConfig::default()
            },
            deny_policy: Policy::default(),
        },
    )
    .await
    .unwrap();
    driver.set_watchdog_for_test(
        Duration::from_millis(40),
        Duration::from_millis(60),
        Some(agy_dir.clone()),
    );

    // Flip DB row to idle after a short delay while `send_turn` is waiting.
    let db_for_flip = db_path.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(90)).await;
        let conn = Connection::open(&db_for_flip).unwrap();
        conn.execute(
            "UPDATE conversation_summaries
             SET status = 'CASCADE_RUN_STATUS_IDLE', not_fully_idle = 0
             WHERE conversation_id = 'dddd1111-2222-3333-4444-555555555555'",
            [],
        )
        .unwrap();
    });

    assert_eq!(driver.conversation_id(), Some(conv_id));
    let out = tokio::time::timeout(
        Duration::from_secs(3),
        driver.send_turn("Do work", None, None),
    )
    .await
    .expect("watchdog must synthesize completion instead of hanging")
    .expect("synthesized completion should succeed");
    assert_eq!(out.text, "Partial text before drop");
    assert_eq!(out.title.as_deref(), Some("Dropped Reply Title"));
    assert!(!out.is_error);
    driver.close().await;

    // Child exit without closing stdout (simulated via background sleep holding pipe FD)
    // must return a clean error rather than blocking forever.
    let mock_exit = dir.join("mock-agy-exit.sh");
    write_executable(
        &mock_exit,
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"eeee1111-2222-3333-4444-555555555555"}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      sleep 5 &
      exit 1
      ;;
  esac
done
"#,
    );
    let mut exit_driver = AcpCodingDriver::spawn(
        CodingCli::Agy,
        DriverSpawnConfig {
            session_id: "cs-watch02".to_string(),
            cwd: dir.clone(),
            model: None,
            resume_conv_id: None,
            coding_config: CodingConfig {
                agy_bin: mock_exit.to_string_lossy().into_owned(),
                direnv: false,
                ..CodingConfig::default()
            },
            deny_policy: Policy::default(),
        },
    )
    .await
    .unwrap();
    exit_driver.set_watchdog_for_test(
        Duration::from_millis(40),
        Duration::from_secs(30),
        Some(agy_dir),
    );
    let err = tokio::time::timeout(
        Duration::from_secs(2),
        exit_driver.send_turn("Crash", None, None),
    )
    .await
    .expect("child exit watchdog must unblock prompt wait")
    .expect_err("exited child must return an error");
    assert!(err.to_string().contains("agy session/prompt failed"));
    exit_driver.close().await;

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn agy_driver_enforces_deny_policy_on_permission_requests() {
    let dir = temp_dir("agy-deny-policy");
    let log_file = dir.join("perm-decisions.log");
    let mock_bin = dir.join("mock-agy-perms.sh");
    let script = format!(
        r#"#!/bin/sh
LOG="{log}"
read_reply() {{
  IFS= read -r resp
  echo "$resp" >> "$LOG"
}}
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"11112222-3333-4444-5555-666677778888"}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      pid=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      for spec in \
        '101|execute|run_command|sudo id' \
        '102|execute|run_command|nixos-rebuild switch' \
        '103|execute|run_command|nh os switch' \
        '104|execute|run_command|home-manager switch' \
        '105|execute|run_command|systemd-run --user sudo id' \
        '106|execute|run_command|cargo test' \
        '107|execute|run_command|git status' \
        '108|read|read_file|'
      do
        req_id=$(printf '%s' "$spec" | cut -d'|' -f1)
        kind=$(printf '%s' "$spec" | cut -d'|' -f2)
        name=$(printf '%s' "$spec" | cut -d'|' -f3)
        cmd=$(printf '%s' "$spec" | cut -d'|' -f4)
        if [ -n "$cmd" ]; then
          printf '{{"jsonrpc":"2.0","id":%s,"method":"session/request_permission","params":{{"sessionId":"11112222-3333-4444-5555-666677778888","toolCall":{{"toolCallId":"tc-%s","kind":"%s","name":"%s","rawInput":{{"CommandLine":"%s"}}}},"options":[{{"optionId":"allow","kind":"allow_once"}},{{"optionId":"deny","kind":"reject_once"}}]}}}}\n' "$req_id" "$req_id" "$kind" "$name" "$cmd"
        else
          printf '{{"jsonrpc":"2.0","id":%s,"method":"session/request_permission","params":{{"sessionId":"11112222-3333-4444-5555-666677778888","toolCall":{{"toolCallId":"tc-%s","kind":"%s","name":"%s","rawInput":{{"Path":"/tmp/example.rs"}}}},"options":[{{"optionId":"allow","kind":"allow_once"}},{{"optionId":"deny","kind":"reject_once"}}]}}}}\n' "$req_id" "$req_id" "$kind" "$name"
        fi
        read_reply
      done
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"11112222-3333-4444-5555-666677778888","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"All done."}}}}}}}}\n'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$pid"
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
        log = log_file.display()
    );
    write_executable(&mock_bin, &script);

    let policy = Policy::new(&[
        "sudo".to_string(),
        "nixos-rebuild".to_string(),
        "nh".to_string(),
        "home-manager".to_string(),
    ]);
    let mut driver = AcpCodingDriver::spawn(
        CodingCli::Agy,
        DriverSpawnConfig {
            session_id: "cs-perm01".to_string(),
            cwd: dir.clone(),
            model: None,
            resume_conv_id: None,
            coding_config: CodingConfig {
                agy_bin: mock_bin.to_string_lossy().into_owned(),
                direnv: false,
                ..CodingConfig::default()
            },
            deny_policy: policy,
        },
    )
    .await
    .unwrap();

    let out = driver.send_turn("Run checks", None, None).await.unwrap();
    assert_eq!(out.text, "All done.");
    driver.close().await;

    let lines: Vec<serde_json::Value> = fs::read_to_string(&log_file)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 8);
    let decision = |id: u64| {
        lines
            .iter()
            .find(|v| v.get("id").and_then(|x| x.as_u64()) == Some(id))
            .and_then(|v| v.pointer("/result/outcome/optionId"))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string()
    };
    // Denied commands must receive `deny` (reject_once).
    for denied_id in [101, 102, 103, 104, 105] {
        assert_eq!(
            decision(denied_id),
            "deny",
            "expected request {denied_id} to be rejected"
        );
    }
    // Allowed commands and non-execute tools must receive `allow` (allow_once).
    for allowed_id in [106, 107, 108] {
        assert_eq!(
            decision(allowed_id),
            "allow",
            "expected request {allowed_id} to be approved"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn agy_driver_enforces_optional_tool_and_turn_caps_while_zero_is_unlimited() {
    let dir = temp_dir("agy-caps");

    // 1. Mock script that performs 3 tool calls (each emitting tool_call + matching permission).
    let mock_tools = dir.join("mock-agy-tools.sh");
    let tools_script = r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"22223333-4444-5555-6666-777788889999"}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      pid=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      cancelled=0
      for n in 1 2 3; do
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"22223333-4444-5555-6666-777788889999","update":{"sessionUpdate":"tool_call","toolCallId":"tc-%s","kind":"execute","name":"run_command","rawInput":{"CommandLine":"echo %s"}}}}\n' "$n" "$n"
        printf '{"jsonrpc":"2.0","id":%s,"method":"session/request_permission","params":{"sessionId":"22223333-4444-5555-6666-777788889999","toolCall":{"toolCallId":"tc-%s","kind":"execute","name":"run_command","rawInput":{"CommandLine":"echo %s"}},"options":[{"optionId":"allow","kind":"allow_once"},{"optionId":"deny","kind":"reject_once"}]}}\n' "$((200 + n))" "$n" "$n"
        IFS= read -r reply
        case "$reply" in
          *'"method":"session/cancel"'*|*'"outcome":"cancelled"'*)
            cancelled=1
            break
            ;;
        esac
      done
      if [ "$cancelled" = "1" ]; then
        printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"cancelled"}}\n' "$pid"
      else
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"22223333-4444-5555-6666-777788889999","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Three calls completed."}}}}\n'
        printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$pid"
      fi
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0
      ;;
  esac
done
"#;
    write_executable(&mock_tools, tools_script);

    // 1a. Default caps (`max_tool_calls = 0`, `max_turn_secs = 0`) are unlimited -> all 3 succeed.
    let mut unlimited_driver = AcpCodingDriver::spawn(
        CodingCli::Agy,
        DriverSpawnConfig {
            session_id: "cs-cap0".to_string(),
            cwd: dir.clone(),
            model: None,
            resume_conv_id: None,
            coding_config: CodingConfig {
                agy_bin: mock_tools.to_string_lossy().into_owned(),
                max_turn_secs: 0,
                max_tool_calls: 0,
                direnv: false,
                ..CodingConfig::default()
            },
            deny_policy: Policy::default(),
        },
    )
    .await
    .unwrap();
    let out = unlimited_driver
        .send_turn("Run 3 tools", None, None)
        .await
        .unwrap();
    assert_eq!(out.text, "Three calls completed.");
    unlimited_driver.close().await;

    // 1b. `max_tool_calls = 2` allows 2 deduplicated tool calls and cancels on the 3rd.
    let mut capped_tools_driver = AcpCodingDriver::spawn(
        CodingCli::Agy,
        DriverSpawnConfig {
            session_id: "cs-cap2".to_string(),
            cwd: dir.clone(),
            model: None,
            resume_conv_id: None,
            coding_config: CodingConfig {
                agy_bin: mock_tools.to_string_lossy().into_owned(),
                max_turn_secs: 0,
                max_tool_calls: 2,
                direnv: false,
                ..CodingConfig::default()
            },
            deny_policy: Policy::default(),
        },
    )
    .await
    .unwrap();
    let err = capped_tools_driver
        .send_turn("Run 3 tools", None, None)
        .await
        .expect_err("3rd tool call must trigger max_tool_calls cap");
    assert!(
        err.to_string().contains("max_tool_calls (2)"),
        "unexpected error: {err:#}"
    );
    capped_tools_driver.close().await;

    // 2. Mock script that hangs until `session/cancel` to verify `max_turn_secs` enforcement.
    let mock_slow = dir.join("mock-agy-slow.sh");
    let slow_script = r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"33334444-5555-6666-7777-888899990000"}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      pid=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      while IFS= read -r subline; do
        case "$subline" in
          *'"method":"session/cancel"'*)
            printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"cancelled"}}\n' "$pid"
            break
            ;;
        esac
      done
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0
      ;;
  esac
done
"#;
    write_executable(&mock_slow, slow_script);

    let mut timed_driver = AcpCodingDriver::spawn(
        CodingCli::Agy,
        DriverSpawnConfig {
            session_id: "cs-cap-time".to_string(),
            cwd: dir.clone(),
            model: None,
            resume_conv_id: None,
            coding_config: CodingConfig {
                agy_bin: mock_slow.to_string_lossy().into_owned(),
                max_turn_secs: 1,
                max_tool_calls: 0,
                direnv: false,
                ..CodingConfig::default()
            },
            deny_policy: Policy::default(),
        },
    )
    .await
    .unwrap();
    timed_driver.set_caps_for_test(Some(Duration::from_millis(120)), 0);
    let err = tokio::time::timeout(
        Duration::from_secs(2),
        timed_driver.send_turn("Slow task", None, None),
    )
    .await
    .expect("max_turn_secs must cancel slow turn promptly")
    .expect_err("slow turn exceeding max_turn_secs must return an error");
    assert!(
        err.to_string().contains("max_turn_secs"),
        "unexpected timeout error: {err:#}"
    );
    timed_driver.close().await;

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn claude_acp_driver_capabilities_chrome_mode_model_fallback_and_deny_policy() {
    let dir = temp_dir("claude-acp-full");
    let rpc_log = dir.join("rpc.jsonl");
    let env_log = dir.join("env.log");
    let fake_claude_bin = dir.join("fake-claude");
    write_executable(&fake_claude_bin, "#!/bin/sh\nexit 0\n");

    let mock_acp = dir.join("mock-claude-acp.sh");
    let script = format!(
        r#"#!/bin/sh
RPC_LOG="{rpc}"
ENV_LOG="{env}"
printf 'PROTO=%s EXEC=%s\n' "${{CLAUDE_AGENT_ACP_PROTOCOL:-}}" "${{CLAUDE_CODE_EXECUTABLE:-}}" >> "$ENV_LOG"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$RPC_LOG"
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"77771111-2222-3333-4444-555555555555","modes":{{"currentModeId":"default"}}}}}}\n' "$id"
      ;;
    *'"method":"session/resume"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"77771111-2222-3333-4444-555555555555","modes":{{"currentModeId":"auto"}}}}}}\n' "$id"
      ;;
    *'"method":"session/set_mode"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      ;;
    *'"method":"session/set_config_option"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      # Reject set_config_option to test fallback to session/set_model.
      printf '{{"jsonrpc":"2.0","id":%s,"error":{{"code":-32601,"message":"not supported"}}}}\n' "$id"
      ;;
    *'"method":"session/set_model"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      pid=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":501,"method":"session/request_permission","params":{{"sessionId":"77771111-2222-3333-4444-555555555555","toolCall":{{"toolCallId":"tc-1","kind":"execute","name":"Bash","rawInput":{{"command":"sudo rm -rf /tmp/x"}}}},"options":[{{"optionId":"allow","kind":"allow_once"}},{{"optionId":"deny","kind":"reject_once"}}]}}}}\n'
      IFS= read -r perm1
      printf '%s\n' "$perm1" >> "$RPC_LOG"
      printf '{{"jsonrpc":"2.0","id":502,"method":"session/request_permission","params":{{"sessionId":"77771111-2222-3333-4444-555555555555","toolCall":{{"toolCallId":"tc-2","kind":"execute","name":"Bash","rawInput":{{"command":"cargo test"}}}},"options":[{{"optionId":"allow","kind":"allow_once"}},{{"optionId":"deny","kind":"reject_once"}}]}}}}\n'
      IFS= read -r perm2
      printf '%s\n' "$perm2" >> "$RPC_LOG"
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"77771111-2222-3333-4444-555555555555","update":{{"sessionUpdate":"session_info_update","title":"Verified Claude Title"}}}}}}\n'
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"77771111-2222-3333-4444-555555555555","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"Claude ACP reply."}}}}}}}}\n'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$pid"
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
        rpc = rpc_log.display(),
        env = env_log.display()
    );
    write_executable(&mock_acp, &script);

    // 1. New session with claude_chrome = true, permission_mode = "auto" (differs from "default"),
    //    model = "claude-sonnet-4-6" (falls back to session/set_model).
    let mut driver = AcpCodingDriver::spawn(
        CodingCli::Claude,
        DriverSpawnConfig {
            session_id: "cs-claude-1".to_string(),
            cwd: dir.clone(),
            model: Some("claude-sonnet-4-6".to_string()),
            resume_conv_id: None,
            coding_config: CodingConfig {
                claude_bin: fake_claude_bin.to_string_lossy().into_owned(),
                claude_acp_bin: mock_acp.to_string_lossy().into_owned(),
                claude_permission_mode: "auto".to_string(),
                claude_chrome: true,
                direnv: false,
                ..CodingConfig::default()
            },
            deny_policy: Policy::new(&["sudo".to_string()]),
        },
    )
    .await
    .unwrap();

    let out = driver
        .send_turn("Check permissions", None, None)
        .await
        .unwrap();
    assert_eq!(out.text, "Claude ACP reply.");
    assert_eq!(out.title.as_deref(), Some("Verified Claude Title"));
    driver.close().await;

    // 2. Resume session with claude_chrome = false and currentModeId already matching "auto" ->
    //    must omit _meta and skip session/set_mode!
    let driver2 = AcpCodingDriver::spawn(
        CodingCli::Claude,
        DriverSpawnConfig {
            session_id: "cs-claude-1".to_string(),
            cwd: dir.clone(),
            model: Some("claude-sonnet-4-6".to_string()),
            resume_conv_id: Some("77771111-2222-3333-4444-555555555555".to_string()),
            coding_config: CodingConfig {
                claude_bin: fake_claude_bin.to_string_lossy().into_owned(),
                claude_acp_bin: mock_acp.to_string_lossy().into_owned(),
                claude_permission_mode: "auto".to_string(),
                claude_chrome: false,
                direnv: false,
                ..CodingConfig::default()
            },
            deny_policy: Policy::default(),
        },
    )
    .await
    .unwrap();
    driver2.close().await;

    let env_text = fs::read_to_string(&env_log).unwrap();
    assert!(
        env_text.contains(&format!(
            "PROTO=v1 EXEC={}",
            fake_claude_bin.to_string_lossy()
        )),
        "expected CLAUDE_AGENT_ACP_PROTOCOL=v1 and CLAUDE_CODE_EXECUTABLE: {env_text}"
    );

    let msgs: Vec<serde_json::Value> = fs::read_to_string(&rpc_log)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();

    // Verify initialize advertises clientCapabilities.elicitation.form
    let init = msgs
        .iter()
        .find(|m| m.get("method").and_then(|v| v.as_str()) == Some("initialize"))
        .unwrap();
    assert!(
        init.pointer("/params/clientCapabilities/elicitation/form")
            .is_some(),
        "initialize must advertise elicitation.form: {init}"
    );

    // Verify session/new includes chrome extraArgs (boolean flag -> null)
    let new_req = msgs
        .iter()
        .find(|m| m.get("method").and_then(|v| v.as_str()) == Some("session/new"))
        .unwrap();
    assert_eq!(
        new_req.pointer("/params/_meta/claudeCode/options/extraArgs/chrome"),
        Some(&serde_json::Value::Null)
    );

    // Verify session/resume (claude_chrome = false) omits _meta
    let resume_req = msgs
        .iter()
        .find(|m| m.get("method").and_then(|v| v.as_str()) == Some("session/resume"))
        .unwrap();
    assert!(
        resume_req.pointer("/params/_meta").is_none(),
        "claude_chrome=false must omit _meta: {resume_req}"
    );

    // Verify session/set_mode called exactly once (only for session/new where currentModeId was "default")
    let set_modes: Vec<&serde_json::Value> = msgs
        .iter()
        .filter(|m| m.get("method").and_then(|v| v.as_str()) == Some("session/set_mode"))
        .collect();
    assert_eq!(set_modes.len(), 1);
    assert_eq!(
        set_modes[0].pointer("/params/modeId"),
        Some(&serde_json::json!("auto"))
    );

    // Verify model fallback: both new and resume tried set_config_option then fell back to set_model
    let set_cfg_count = msgs
        .iter()
        .filter(|m| m.get("method").and_then(|v| v.as_str()) == Some("session/set_config_option"))
        .count();
    let set_model_count = msgs
        .iter()
        .filter(|m| m.get("method").and_then(|v| v.as_str()) == Some("session/set_model"))
        .count();
    assert_eq!(set_cfg_count, 2);
    assert_eq!(set_model_count, 2);

    // Verify permission decisions: sudo rejected ("deny"), cargo test approved ("allow")
    let p501 = msgs
        .iter()
        .find(|m| m.get("id").and_then(|v| v.as_u64()) == Some(501))
        .unwrap();
    assert_eq!(
        p501.pointer("/result/outcome/optionId"),
        Some(&serde_json::json!("deny"))
    );
    let p502 = msgs
        .iter()
        .find(|m| m.get("id").and_then(|v| v.as_u64()) == Some(502))
        .unwrap();
    assert_eq!(
        p502.pointer("/result/outcome/optionId"),
        Some(&serde_json::json!("allow"))
    );

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn claude_elicitation_flow_wakes_waiters_answers_validates_and_pauses_turn_timer() {
    let dir = temp_dir("claude-elicit");
    let state_dir = dir.join("state");
    fs::create_dir_all(&state_dir).unwrap();
    let reply_log = dir.join("elicit-replies.jsonl");

    // Mock claude-agent-acp that sends 4 sequential `elicitation/create` requests in one turn:
    // 1. Single-select (answered with case-insensitive plain text -> PostgreSQL)
    // 2. Single-select with custom_key (answered with custom free text -> DuckDB)
    // 3. Multi-question (single-select + multi-select; plain text rejected, --answers-json accepted)
    // 4. Decline (answered with action = "decline")
    let mock_acp = dir.join("mock-claude-elicit.sh");
    let script = format!(
        r#"#!/bin/sh
LOG="{log}"
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"88881111-2222-3333-4444-555555555555","modes":{{"currentModeId":"auto"}}}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      pid=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      # Q1: single-select
      printf '{{"jsonrpc":"2.0","id":901,"method":"elicitation/create","params":{{"sessionId":"88881111-2222-3333-4444-555555555555","mode":"form","toolCallId":"tc-q1","message":"Pick a DB","requestedSchema":{{"type":"object","properties":{{"question_0":{{"type":"string","title":"DB","description":"Which DB?","oneOf":[{{"const":"PostgreSQL","title":"PostgreSQL","description":"SQL"}},{{"const":"SQLite","title":"SQLite"}}]}},"question_0_custom":{{"type":"string"}}}}}}}}}}\n'
      IFS= read -r r1
      printf '%s\n' "$r1" >> "$LOG"
      # Q2: custom free-text fallback
      printf '{{"jsonrpc":"2.0","id":902,"method":"elicitation/create","params":{{"sessionId":"88881111-2222-3333-4444-555555555555","mode":"form","toolCallId":"tc-q2","message":"Pick analytics DB","requestedSchema":{{"type":"object","properties":{{"question_0":{{"type":"string","title":"Analytics","oneOf":[{{"const":"ClickHouse","title":"ClickHouse"}}]}},"question_0_custom":{{"type":"string"}}}}}}}}}}\n'
      IFS= read -r r2
      printf '%s\n' "$r2" >> "$LOG"
      # Q3: multi-question (single + multi-select)
      printf '{{"jsonrpc":"2.0","id":903,"method":"elicitation/create","params":{{"sessionId":"88881111-2222-3333-4444-555555555555","mode":"form","toolCallId":"tc-q3","message":"Configure stack","requestedSchema":{{"type":"object","properties":{{"question_0":{{"type":"string","title":"Runtime","oneOf":[{{"const":"Tokio","title":"Tokio"}}]}},"question_1":{{"type":"array","title":"Modules","items":{{"anyOf":[{{"const":"Auth","title":"Auth"}},{{"const":"Metrics","title":"Metrics"}}]}}}},"question_1_custom":{{"type":"string"}}}}}}}}}}\n'
      IFS= read -r r3
      printf '%s\n' "$r3" >> "$LOG"
      # Q4: decline
      printf '{{"jsonrpc":"2.0","id":904,"method":"elicitation/create","params":{{"sessionId":"88881111-2222-3333-4444-555555555555","mode":"form","toolCallId":"tc-q4","message":"Optional telemetry?","requestedSchema":{{"type":"object","properties":{{"question_0":{{"type":"string","oneOf":[{{"const":"Yes","title":"Yes"}}]}}}}}}}}}}\n'
      IFS= read -r r4
      printf '%s\n' "$r4" >> "$LOG"
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"88881111-2222-3333-4444-555555555555","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"All 4 elicitations handled."}}}}}}}}\n'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$pid"
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
        log = reply_log.display()
    );
    write_executable(&mock_acp, &script);

    let (store, _) = Store::open(&state_dir, &HistoryConfig::default()).unwrap();
    let mgr = Arc::new(CodingManager::new(
        store,
        CodingConfig {
            claude_acp_bin: mock_acp.to_string_lossy().into_owned(),
            direnv: false,
            ..CodingConfig::default()
        },
        state_dir.clone(),
        PathBuf::new(),
        6000,
        Policy::default(),
    ));

    let started = mgr
        .start_session(StartCodingSessionParams {
            cli: Some(CodingCli::Claude),
            cwd: dir.clone(),
            prompt: "Ask questions".to_string(),
            project_slug: None,
            title: None,
            model: None,
            parent_turn_id: None,
        })
        .await
        .unwrap();

    // 1. wait_sessions must wake immediately on NeedsAttention for Q1!
    let (views, timed_out) = tokio::time::timeout(
        Duration::from_secs(3),
        mgr.wait_sessions(std::slice::from_ref(&started.id), None),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!timed_out);
    assert_eq!(views[0].record.status, CodingSessionStatus::NeedsAttention);
    let q1 = views[0].record.pending_question.as_ref().unwrap();
    assert_eq!(q1.message, "Pick a DB");
    assert_eq!(q1.questions[0].key, "question_0");

    // send_turn must be rejected while in NeedsAttention.
    let send_err = mgr
        .send_turn(&started.id, "try sending".to_string())
        .await
        .expect_err("send_turn must fail while NeedsAttention");
    assert!(send_err.to_string().contains("coding answer"));

    // Answer Q1 with case-insensitive plain text -> canonical "PostgreSQL".
    let after_q1 = mgr
        .answer_question(&started.id, "accept", None, Some("postgresql".to_string()))
        .await
        .unwrap();
    assert_eq!(after_q1.status, CodingSessionStatus::Running);
    assert!(after_q1.pending_question.is_none());

    // 2. Wait for Q2 and answer with custom free text -> question_0_custom.
    let (views2, _) = tokio::time::timeout(
        Duration::from_secs(3),
        mgr.wait_sessions(std::slice::from_ref(&started.id), None),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(views2[0].record.status, CodingSessionStatus::NeedsAttention);
    assert_eq!(
        views2[0].record.pending_question.as_ref().unwrap().message,
        "Pick analytics DB"
    );
    mgr.answer_question(&started.id, "accept", None, Some("DuckDB".to_string()))
        .await
        .unwrap();

    // 3. Wait for Q3 (multi-question). Plain text MUST fail with helpful key list AND leave Q3 pending!
    let (views3, _) = tokio::time::timeout(
        Duration::from_secs(3),
        mgr.wait_sessions(std::slice::from_ref(&started.id), None),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(views3[0].record.status, CodingSessionStatus::NeedsAttention);
    let multi_err = mgr
        .answer_question(&started.id, "accept", None, Some("Tokio".to_string()))
        .await
        .expect_err("plain text on multi-question must return an error");
    assert!(multi_err.to_string().contains("question_0"));
    assert!(multi_err.to_string().contains("question_1"));

    // Structured JSON succeeds!
    mgr.answer_question(
        &started.id,
        "accept",
        Some(serde_json::json!({
            "question_0": "tokio",
            "question_1": ["auth", "metrics"]
        })),
        None,
    )
    .await
    .unwrap();

    // 4. Wait for Q4 and decline.
    let (views4, _) = tokio::time::timeout(
        Duration::from_secs(3),
        mgr.wait_sessions(std::slice::from_ref(&started.id), None),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(views4[0].record.status, CodingSessionStatus::NeedsAttention);
    mgr.answer_question(&started.id, "decline", None, None)
        .await
        .unwrap();

    // 5. Wait for final Idle completion.
    let (done_views, _) = tokio::time::timeout(
        Duration::from_secs(3),
        mgr.wait_sessions(std::slice::from_ref(&started.id), None),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(done_views[0].record.status, CodingSessionStatus::Idle);
    assert_eq!(done_views[0].record.pending_question, None);
    assert_eq!(
        done_views[0].record.last_summary,
        "All 4 elicitations handled."
    );

    let replies: Vec<serde_json::Value> = fs::read_to_string(&reply_log)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(replies.len(), 4);
    assert_eq!(
        replies[0]["result"],
        serde_json::json!({"action": "accept", "content": {"question_0": "PostgreSQL"}})
    );
    assert_eq!(
        replies[1]["result"],
        serde_json::json!({"action": "accept", "content": {"question_0_custom": "DuckDB"}})
    );
    assert_eq!(
        replies[2]["result"],
        serde_json::json!({
            "action": "accept",
            "content": {
                "question_0": "Tokio",
                "question_1": ["Auth", "Metrics"]
            }
        })
    );
    assert_eq!(
        replies[3]["result"],
        serde_json::json!({"action": "decline"})
    );

    mgr.shutdown_all().await;

    // 6. Verify max_turn_secs pauses while waiting on elicitation!
    let mock_timer = dir.join("mock-claude-timer.sh");
    write_executable(
        &mock_timer,
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"88882222-3333-4444-5555-666666666666","modes":{"currentModeId":"auto"}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      pid=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":950,"method":"elicitation/create","params":{"sessionId":"88882222-3333-4444-5555-666666666666","mode":"form","message":"Wait a moment?","requestedSchema":{"type":"object","properties":{"question_0":{"type":"string"}}}}}\n'
      IFS= read -r _reply
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"88882222-3333-4444-5555-666666666666","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Resumed after pause."}}}}\n'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$pid"
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
    );

    let mut timer_driver = AcpCodingDriver::spawn(
        CodingCli::Claude,
        DriverSpawnConfig {
            session_id: "cs-timer".to_string(),
            cwd: dir.clone(),
            model: None,
            resume_conv_id: None,
            coding_config: CodingConfig {
                claude_acp_bin: mock_timer.to_string_lossy().into_owned(),
                direnv: false,
                ..CodingConfig::default()
            },
            deny_policy: Policy::default(),
        },
    )
    .await
    .unwrap();
    // 200ms turn budget, but we park in elicitation for 350ms -> must NOT time out!
    timer_driver.set_caps_for_test(Some(Duration::from_millis(200)), 0);
    let sink: hey_computer::coding::ElicitationSink = Arc::new(|_q| {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(350)).await;
            let mut content = serde_json::Map::new();
            content.insert("question_0".to_string(), serde_json::json!("ok"));
            CodingElicitationReply::Accept(content)
        })
    });
    let out = tokio::time::timeout(
        Duration::from_secs(3),
        timer_driver.send_turn("Pause timer test", None, Some(sink)),
    )
    .await
    .expect("turn should complete promptly after answer")
    .expect("turn timer must be paused during elicitation");
    assert_eq!(out.text, "Resumed after pause.");
    timer_driver.close().await;

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn stop_and_shutdown_during_needs_attention_cancel_elicitation_cleanly() {
    let dir = temp_dir("claude-elicit-cancel");
    let state_dir = dir.join("state");
    fs::create_dir_all(&state_dir).unwrap();
    let reply_log = dir.join("cancel-replies.jsonl");

    let mock_acp = dir.join("mock-claude-elicit-hang.sh");
    let script = format!(
        r#"#!/bin/sh
LOG="{log}"
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"66661111-2222-3333-4444-555555555555","modes":{{"currentModeId":"auto"}}}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      pid=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":999,"method":"elicitation/create","params":{{"sessionId":"66661111-2222-3333-4444-555555555555","mode":"form","message":"Proceed?","requestedSchema":{{"type":"object","properties":{{"question_0":{{"type":"string"}}}}}}}}}}\n'
      IFS= read -r r1
      printf '%s\n' "$r1" >> "$LOG"
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"cancelled"}}}}\n' "$pid"
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
        log = reply_log.display()
    );
    write_executable(&mock_acp, &script);

    let (store, _) = Store::open(&state_dir, &HistoryConfig::default()).unwrap();
    let mgr = Arc::new(CodingManager::new(
        store,
        CodingConfig {
            claude_acp_bin: mock_acp.to_string_lossy().into_owned(),
            direnv: false,
            ..CodingConfig::default()
        },
        state_dir.clone(),
        PathBuf::new(),
        6000,
        Policy::default(),
    ));

    let started = mgr
        .start_session(StartCodingSessionParams {
            cli: Some(CodingCli::Claude),
            cwd: dir.clone(),
            prompt: "Wait on question".to_string(),
            project_slug: None,
            title: None,
            model: None,
            parent_turn_id: None,
        })
        .await
        .unwrap();

    let (views, _) = tokio::time::timeout(
        Duration::from_secs(3),
        mgr.wait_sessions(std::slice::from_ref(&started.id), None),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(views[0].record.status, CodingSessionStatus::NeedsAttention);

    // Calling stop() while parked in NeedsAttention must cancel elicitation and unwind immediately.
    let stopped = tokio::time::timeout(Duration::from_secs(3), mgr.stop(&started.id))
        .await
        .expect("stop during NeedsAttention must not hang")
        .unwrap();
    assert_eq!(stopped.status, CodingSessionStatus::Exited);
    assert_eq!(stopped.pending_question, None);

    let logged: serde_json::Value =
        serde_json::from_str(fs::read_to_string(&reply_log).unwrap().trim()).unwrap();
    assert_eq!(logged["result"], serde_json::json!({"action": "cancel"}));

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn resolve_direnv_env_parses_entries_and_fails_open() {
    let dir = temp_dir("direnv-resolve");

    // 1. Valid JSON with Some and None values
    let ok_bin = dir.join("direnv-ok.sh");
    write_executable(
        &ok_bin,
        r#"#!/bin/sh
printf '{"FOO":"bar","REMOVED":null}\n'
"#,
    );
    let resolved =
        resolve_direnv_env_with_bin(ok_bin.to_str().unwrap(), &dir, Duration::from_secs(2))
            .await
            .expect("valid direnv export json must parse");
    assert_eq!(resolved.get("FOO"), Some(&Some("bar".to_string())));
    assert_eq!(resolved.get("REMOVED"), Some(&None));

    // 2. Empty stdout (no .envrc) -> None
    let empty_bin = dir.join("direnv-empty.sh");
    write_executable(&empty_bin, "#!/bin/sh\nexit 0\n");
    assert_eq!(
        resolve_direnv_env_with_bin(empty_bin.to_str().unwrap(), &dir, Duration::from_secs(2))
            .await,
        None
    );

    // 3. Non-zero exit -> fail-open None
    let err_bin = dir.join("direnv-err.sh");
    write_executable(&err_bin, "#!/bin/sh\necho 'blocked' >&2\nexit 1\n");
    assert_eq!(
        resolve_direnv_env_with_bin(err_bin.to_str().unwrap(), &dir, Duration::from_secs(2)).await,
        None
    );

    // 4. Malformed JSON -> fail-open None
    let bad_json = dir.join("direnv-bad.sh");
    write_executable(&bad_json, "#!/bin/sh\nprintf 'not-json'\n");
    assert_eq!(
        resolve_direnv_env_with_bin(bad_json.to_str().unwrap(), &dir, Duration::from_secs(2)).await,
        None
    );

    // 5. Timeout -> fail-open None
    let slow_bin = dir.join("direnv-slow.sh");
    write_executable(&slow_bin, "#!/bin/sh\nsleep 5\n");
    assert_eq!(
        resolve_direnv_env_with_bin(slow_bin.to_str().unwrap(), &dir, Duration::from_millis(80))
            .await,
        None
    );

    // 6. Missing binary -> fail-open None
    assert_eq!(
        resolve_direnv_env_with_bin(
            dir.join("no-such-direnv").to_str().unwrap(),
            &dir,
            Duration::from_secs(2)
        )
        .await,
        None
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn parse_single_question_ask_user_question_preserves_header_and_message_text() {
    // Matches real `claude-agent-acp` 0.114.0 shape when `questions.length === 1`:
    // `message` holds the question text, `question_0.title` holds the short header chip,
    // and `question_0.description` is intentionally omitted.
    let params = serde_json::json!({
        "mode": "form",
        "sessionId": "11111111-2222-3333-4444-555555555555",
        "toolCallId": "toolu_single",
        "message": "Which database migration strategy should we use?",
        "requestedSchema": {
            "type": "object",
            "properties": {
                "question_0": {
                    "type": "string",
                    "title": "Migration",
                    "oneOf": [
                        {"const": "Expand-Contract", "title": "Expand-Contract", "description": "Zero downtime"},
                        {"const": "In-Place", "title": "In-Place"}
                    ]
                },
                "question_0_custom": {
                    "type": "string",
                    "title": "Other"
                }
            }
        }
    });
    let parsed = hey_computer::coding::parse_elicitation_params(&params);
    assert_eq!(parsed.mode, "form");
    assert_eq!(parsed.questions.len(), 1);
    assert_eq!(parsed.questions[0].header.as_deref(), Some("Migration"));
    assert_eq!(
        parsed.questions[0].question,
        "Which database migration strategy should we use?"
    );
    assert_eq!(parsed.questions[0].options.len(), 2);
}

#[tokio::test]
async fn non_form_elicitation_and_invalid_model_config_option_fail_cleanly() {
    let dir = temp_dir("claude-review-regressions");

    // 1. Non-form (`mode: "url"`) elicitation must be cancelled immediately without calling sink.
    let url_reply_log = dir.join("url-reply.jsonl");
    let mock_url = dir.join("mock-claude-url.sh");
    let script = format!(
        r#"#!/bin/sh
LOG="{log}"
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"88881111-2222-3333-4444-555555555555","modes":{{"currentModeId":"auto"}}}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      pid=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":701,"method":"elicitation/create","params":{{"mode":"url","sessionId":"88881111-2222-3333-4444-555555555555","message":"Authenticate MCP","url":"https://example.invalid/auth","elicitationId":"e-1"}}}}\n'
      IFS= read -r reply
      printf '%s\n' "$reply" >> "$LOG"
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"88881111-2222-3333-4444-555555555555","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"Continued after url cancel."}}}}}}}}\n'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$pid"
      ;;
    *'"method":"session/close"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
        log = url_reply_log.display()
    );
    write_executable(&mock_url, &script);

    let mut driver = AcpCodingDriver::spawn(
        CodingCli::Claude,
        DriverSpawnConfig {
            session_id: "cs-url-elicit".to_string(),
            cwd: dir.clone(),
            model: None,
            resume_conv_id: None,
            coding_config: CodingConfig {
                claude_acp_bin: mock_url.to_string_lossy().into_owned(),
                direnv: false,
                ..CodingConfig::default()
            },
            deny_policy: Policy::default(),
        },
    )
    .await
    .unwrap();
    let sink_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let sink_flag = Arc::clone(&sink_called);
    let sink: hey_computer::coding::ElicitationSink = Arc::new(move |_q| {
        sink_flag.store(true, std::sync::atomic::Ordering::SeqCst);
        Box::pin(async { CodingElicitationReply::Decline })
    });
    let out = driver
        .send_turn("Test url elicitation", None, Some(sink))
        .await
        .unwrap();
    assert_eq!(out.text, "Continued after url cancel.");
    assert!(
        !sink_called.load(std::sync::atomic::Ordering::SeqCst),
        "url elicitation must be cancelled without invoking form sink"
    );
    let reply_text = fs::read_to_string(&url_reply_log).unwrap();
    assert!(reply_text.contains(r#""action":"cancel""#), "{reply_text}");
    driver.close().await;

    // 2. session/set_config_option returning -32602 must NOT mask the error via session/set_model.
    let mock_bad_model = dir.join("mock-claude-bad-model.sh");
    write_executable(
        &mock_bad_model,
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"88882222-2222-3333-4444-555555555555","modes":{"currentModeId":"auto"}}}\n' "$id"
      ;;
    *'"method":"session/set_config_option"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32602,"message":"Invalid value for config option model: bogus"}}\n' "$id"
      ;;
    *'"method":"session/set_model"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id"
      ;;
  esac
done
"#,
    );
    let err = AcpCodingDriver::spawn(
        CodingCli::Claude,
        DriverSpawnConfig {
            session_id: "cs-bad-model".to_string(),
            cwd: dir.clone(),
            model: Some("bogus".to_string()),
            resume_conv_id: None,
            coding_config: CodingConfig {
                claude_acp_bin: mock_bad_model.to_string_lossy().into_owned(),
                direnv: false,
                ..CodingConfig::default()
            },
            deny_policy: Policy::default(),
        },
    )
    .await
    .err()
    .expect("invalid model must fail");
    let msg = format!("{err:#}");
    assert!(
        msg.contains("Invalid value for config option model: bogus"),
        "expected original -32602 error, got: {msg}"
    );

    let _ = fs::remove_dir_all(&dir);
}
