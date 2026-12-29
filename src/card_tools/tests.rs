use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::json;
use tokio::sync::mpsc;

use super::*;
use crate::config::History;
use crate::policy::Policy;
use crate::protocol::{NodeCapabilities, NodePresence, WsServerFrame};
use crate::server::auth::AuthenticatedDevice;
use crate::store::{DeviceRole, Store};
use crate::widget::{self, CardState, Ctx};

const ALBUM: &str = "4aawyAB9vmqN3uQ7FjRGTy";

struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("hc-card-tools-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A program that writes its arguments to `<dir>/calls`, one call a line. It
/// fails for the room `Attic` and takes very long for `Cellar`.
fn tools_in(dir: &Path) -> Tools {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let path = dir.join("tool");
    let script = format!(
        "#!/bin/sh\n(for a in \"$@\"; do printf '[%s]' \"$a\"; done; echo) >> '{}'\n\
         case \"$*\" in *Attic*) echo 'no room(s) found for given ID(s) [Attic]' >&2;; \
         *Cellar*) sleep 60;; esac\n",
        dir.join("calls").display()
    );
    // A child writes it. A test that forks while this process has the file open would inherit the
    // descriptor, and running it would fail with ETXTBSY.
    let mut child = Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 700 \"$1\"", "sh"])
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(script.as_bytes()).unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
    let path = path.to_string_lossy().into_owned();
    Tools {
        album: path.clone(),
        lights: path,
    }
}

fn no_tools() -> Tools {
    Tools::default()
}

#[test]
fn a_test_has_no_programs_that_it_did_not_name() {
    let command = |arg: &str| ["agy".to_string(), arg.to_string()];
    let agent = |arg: &str, cargo| Tools::for_agent_under(&command(arg), cargo);
    let real = Tools {
        album: "random-album-of-the-day".to_string(),
        lights: "openhue".to_string(),
    };
    assert_eq!(agent("acp", false), real);
    let default = crate::config::Config::default().agent.command;
    assert_eq!(Tools::for_agent_under(&default, false), real);
    for tools in [
        agent("acp", true),
        agent("mock-agent", false),
        Tools::for_agent(&command("acp")),
        Tools::default(),
    ] {
        assert_eq!(tools, no_tools());
        assert!(!tools.can_play_album() && !tools.can_set_lights());
    }
    let nowhere = Tools {
        album: "hey-computer-no-such-program".to_string(),
        lights: "/no/such/program".to_string(),
    };
    assert!(!nowhere.can_play_album() && !nowhere.can_set_lights());
}

/// What the programs write, put together from their sources.
#[test]
fn a_person_reads_the_cause_and_no_code() {
    let signed_out = "error: Error: try to connect to a client\n\nCaused by:\n    0: new session\n    \
                      1: get credentials\n    2: No cached credentials found, please \
                      authenticate the application first.";
    let no_player = "error: Bad request: http error: status code 404 Not Found";
    let desk = Place::Desktop(HostSummary {
        name: "worknix".to_string(),
        ..serde_json::from_value(json!({
            "device_id": "d", "name": "", "online": true, "locked": false, "idle_secs": 0,
            "capabilities": {}, "last_seen_at_ms": 0
        }))
        .unwrap()
    });
    let phone = Asked {
        turn_id: 1,
        conversation_id: 1,
        device_id: Some("phone".to_string()),
    };
    let reads = |job: Job, success: bool, stdout: &str, stderr: &str| {
        let why = job.reason(success, stdout, stderr)?;
        Some(failed(&job, &desk, &phone, &Failure::Said(why.to_string())))
    };
    let album_reads = |stderr: &str| reads(album(), false, "", stderr).unwrap();
    assert_eq!(
        album_reads(signed_out),
        "Spotify on worknix did not play this: nobody is signed in to Spotify there."
    );
    for text in [
        no_player,
        "error: No active Spotify Connect device available",
    ] {
        assert_eq!(
            album_reads(text),
            "Spotify on worknix did not play this: no Spotify player is open. \
             Open Spotify and try again."
        );
    }
    assert_eq!(
        album_reads("error: Error: Os { code: 13 }"),
        "Spotify on worknix did not play this: its player reported a problem."
    );
    assert_eq!(
        reads(album(), true, "Playing on Spotify", "a warning"),
        None
    );

    // `openhue` says that all is well with every one of these.
    for (stdout, stderr, message) in [
        (
            "\nopenhue-cli not configured yet, please run the 'setup' command",
            "",
            "The lights did not change: no Hue bridge is set up there.",
        ),
        (
            "",
            "no room(s) found for given ID(s) [Attic]",
            "The lights did not change: the Hue bridge does not know this room or scene.",
        ),
        (
            "",
            "failed to set room Study: dial tcp 192.0.2.1:443: i/o timeout",
            "The lights did not change: the Hue bridge cannot be reached from there.",
        ),
    ] {
        let read = reads(power("Study"), true, stdout, stderr);
        assert_eq!(read.as_deref(), Some(message));
    }
    assert_eq!(reads(power("Study"), true, "Scene 'x' activated", ""), None);
}

fn calls_in(dir: &Path) -> String {
    let calls = std::fs::read_to_string(dir.join("calls")).unwrap_or_default();
    let _ = std::fs::remove_file(dir.join("calls"));
    calls
}

fn power(room: &str) -> Job {
    Job::SetLights(LightChange::Power {
        room: room.to_string(),
        on: true,
    })
}

fn album() -> Job {
    Job::PlayAlbum(ALBUM.to_string())
}

#[test]
fn a_control_of_a_card_becomes_the_call_that_it_names() {
    let dir = Scratch::new();
    let tools = tools_in(dir.path());
    let ctx = Ctx {
        enacts_plan: false,
        state: CardState::default(),
        automated: false,
    };
    let press = |kind: &str, data: &serde_json::Value, name: &str, value: Option<InputValue>| {
        let card = widget::expand(kind, "T", data, ctx);
        let values = value.map(|v| (name.to_string(), v)).into_iter().collect();
        let job = Job::of(&card.host[name], name, &values).unwrap();
        // As a node gets it.
        let sent = serde_json::to_string(&job.rpc()).unwrap();
        let job = match serde_json::from_str(&sent).unwrap() {
            NodeRpc::PlayAlbum { album_id } => Job::PlayAlbum(album_id),
            NodeRpc::SetLights { change } => Job::SetLights(change),
            other => panic!("{other:?}"),
        };
        assert!(job.can_run(&tools));
        job.run(&tools).unwrap();
        calls_in(dir.path())
    };
    let hue = json!({
        "room": "Study", "scenes": ["Focus"],
        "rooms": [
            {"name": "Study", "on": true, "brightness": 40},
            {"name": "Living Room", "on": false}
        ]
    });
    let text = |s: &str| Some(InputValue::Text(s.to_string()));
    let (off, on) = (Some(InputValue::Bool(false)), Some(InputValue::Bool(true)));
    for (name, value, calls) in [
        ("room.0.on", off, "[set][room][Study][--off]\n"),
        ("room.1.on", on, "[set][room][Living Room][--on]\n"),
        (
            "room.1.level",
            Some(InputValue::Int(35)),
            "[set][room][Living Room][--on][--brightness][35]\n",
        ),
        (
            "room.0.level",
            Some(InputValue::Int(0)),
            "[set][room][Study][--off]\n",
        ),
        (
            "room.0.warmth",
            text("warm"),
            "[set][room][Study][--on][-t][410]\n",
        ),
        (
            "scene",
            text("Focus"),
            "[set][scene][--room][Study][Focus]\n",
        ),
        (
            "off",
            None,
            "[set][room][Study][--off]\n[set][room][Living Room][--off]\n",
        ),
    ] {
        assert_eq!(press("hue_rooms", &hue, name, value), calls, "{name}");
    }
    let data = json!({"artist": "A", "album": "B", "spotifyId": ALBUM});
    assert_eq!(
        press("album_of_the_day", &data, "play", None),
        format!("[--play-id][{ALBUM}]\n")
    );
}

#[test]
fn what_no_card_has_is_not_run() {
    let dir = Scratch::new();
    let tools = tools_in(dir.path());
    let room = || "Study".to_string();
    let level = |percent| {
        Job::SetLights(LightChange::Level {
            room: room(),
            percent,
        })
    };
    let warmth = |mirek| {
        Job::SetLights(LightChange::Warmth {
            room: room(),
            mirek,
        })
    };
    let off = |rooms| Job::SetLights(LightChange::Off { rooms });
    for job in [
        Job::PlayAlbum(String::new()),
        Job::PlayAlbum("--play-current-now".to_string()),
        Job::PlayAlbum("4aawyAB9vmqN3uQ7Fj/../".to_string()),
        power(""),
        power("  "),
        power("--all"),
        power("Study\n"),
        power(&"x".repeat(MAX_NAME_CHARS + 1)),
        level(101),
        warmth(152),
        warmth(501),
        Job::SetLights(LightChange::Scene {
            room: Some("-r".to_string()),
            scene: "Focus".to_string(),
        }),
        Job::SetLights(LightChange::Scene {
            room: None,
            scene: "--help".to_string(),
        }),
        off(Vec::new()),
        off(vec![room(); MAX_ROOMS + 1]),
        off(vec![room(), "--on".to_string()]),
    ] {
        assert!(job.run(&tools).is_err(), "{job:?}");
        assert_eq!(calls_in(dir.path()), "", "{job:?}");
    }
}

#[test]
fn a_room_that_fails_does_not_keep_the_others_lit() {
    let dir = Scratch::new();
    let tools = tools_in(dir.path());
    let off = |rooms: [&str; 2]| {
        Job::SetLights(LightChange::Off {
            rooms: rooms.map(String::from).to_vec(),
        })
    };
    let unknown = "the Hue bridge does not know this room or scene";
    assert_eq!(
        off(["Attic", "Study"]).run(&tools),
        Err(Failure::Said(said(unknown)))
    );
    let both = "[set][room][Attic][--off]\n[set][room][Study][--off]\n";
    assert_eq!(calls_in(dir.path()), both);

    // One time limit for all calls.
    let slow = off(["Cellar", "Study"]).run_within(&tools, Duration::from_millis(400));
    assert_eq!(slow, Err(Failure::TimedOut));
    assert_eq!(calls_in(dir.path()), "[set][room][Cellar][--off]\n");
}

struct Desk {
    device: AuthenticatedDevice,
    presence: NodePresence,
}

fn desk(id: &str, idle_secs: u64, locked: bool) -> Desk {
    Desk {
        device: AuthenticatedDevice {
            id: id.to_string(),
            name: format!("{id}-name"),
            role: DeviceRole::HostNode,
            platform: "linux".to_string(),
            cert_serial: format!("serial-{id}"),
            cert_fingerprint: format!("fp-{id}"),
            capabilities: Vec::new(),
        },
        presence: NodePresence {
            locked,
            idle_secs,
            capabilities: NodeCapabilities {
                play_album: true,
                lights: true,
                ..NodeCapabilities::default()
            },
            ..NodePresence::default()
        },
    }
}

/// How a desktop answers, by its id: with a result, or never.
type Answers = fn(&str) -> Option<NodeRpcResult>;

struct Desktops {
    nodes: Arc<NodeRegistry>,
    /// The ids of the desktops that were asked, in turn.
    asked: mpsc::UnboundedReceiver<String>,
    limits: Limits,
    lights: Lights,
    _dir: Scratch,
}

impl Desktops {
    async fn new(desks: Vec<Desk>, answers: Answers) -> Self {
        let dir = Scratch::new();
        let (store, _) = Store::open(dir.path(), &History::default()).unwrap();
        let nodes = Arc::new(NodeRegistry::new(store, Policy::default()));
        let (asked_tx, asked) = mpsc::unbounded_channel();
        for Desk { device, presence } in desks {
            let (tx, mut rx) = mpsc::channel(8);
            let (conn, replaced) = nodes.register(&device, tx).await;
            nodes.update_presence(&device.id, conn, presence).await;
            let (nodes, asked_tx) = (Arc::clone(&nodes), asked_tx.clone());
            tokio::spawn(async move {
                let _replaced = replaced;
                while let Some(frame) = rx.recv().await {
                    let WsServerFrame::NodeRpcRequest { rpc_id, .. } = frame else {
                        continue;
                    };
                    asked_tx.send(device.id.clone()).unwrap();
                    if let Some(result) = answers(&device.id) {
                        nodes.resolve_rpc(&device.id, conn, &rpc_id, result);
                    }
                }
            });
        }
        Self {
            nodes,
            asked,
            limits: LIMITS,
            lights: Lights::default(),
            _dir: dir,
        }
    }

    /// What a press on `from` comes to, and which desktops were asked.
    async fn press(&mut self, tools: &Tools, job: Job, from: Option<&str>) -> (Ended, Vec<String>) {
        let asked = Asked {
            turn_id: 7,
            conversation_id: 5,
            device_id: from.map(String::from),
        };
        let ended =
            carry_out_within(&self.limits, &self.nodes, &self.lights, tools, job, &asked).await;
        let mut ids = Vec::new();
        while let Ok(id) = self.asked.try_recv() {
            ids.push(id);
        }
        (ended, ids)
    }
}

fn said(text: &str) -> String {
    text.to_string()
}

#[tokio::test]
async fn the_server_does_it_if_it_can_and_else_a_desktop() {
    let dir = Scratch::new();
    let tools = tools_in(dir.path());
    let desks = vec![
        desk("locked", 1, true),
        desk("idle", 90, false),
        desk("used", 3, false),
    ];
    let mut desktops = Desktops::new(desks, |_| Some(NodeRpcResult::Ok)).await;
    let done = |message: &str| Ended::Done(said(message));

    let active = "Playing on your active Spotify player.";
    assert_eq!(
        desktops.press(&tools, album(), Some("used")).await,
        (done(active), vec![])
    );
    assert_eq!(calls_in(dir.path()), format!("[--play-id][{ALBUM}]\n"));
    assert_eq!(
        desktops.press(&tools, power("Study"), Some("phone")).await,
        (done(""), vec![])
    );
    assert_eq!(calls_in(dir.path()), "[set][room][Study][--on]\n");

    // From the phone: the desktop used last. The person is not there.
    assert_eq!(
        desktops.press(&no_tools(), album(), Some("phone")).await,
        (done(active), vec![said("used")])
    );
    // From a desktop: that one.
    assert_eq!(
        desktops.press(&no_tools(), album(), Some("locked")).await,
        (done(active), vec![said("locked")])
    );
    assert_eq!(
        desktops
            .press(&no_tools(), power("Study"), Some("phone"))
            .await,
        (done(""), vec![said("used")])
    );
}

#[tokio::test]
async fn the_next_place_tries_after_a_failure() {
    fn only_b(id: &str) -> Option<NodeRpcResult> {
        Some(match id {
            "b" => NodeRpcResult::Ok,
            _ => Failure::Said("no device\nmore".to_string()).into_result(),
        })
    }
    let dir = Scratch::new();
    let tools = tools_in(dir.path());
    let both = || vec![said("a"), said("b")];
    let mut desktops = Desktops::new(vec![desk("a", 1, false), desk("b", 2, false)], only_b).await;
    assert_eq!(
        desktops.press(&tools, power("Attic"), Some("phone")).await,
        (Ended::Done(String::new()), both())
    );
    assert_eq!(calls_in(dir.path()), "[set][room][Attic][--on]\n");
    assert_eq!(
        desktops.press(&no_tools(), album(), Some("phone")).await,
        (
            Ended::Done(said("Playing on your active Spotify player.")),
            both()
        )
    );

    // The person hears of the first failure.
    let mut desktops = Desktops::new(vec![desk("a", 1, false)], only_b).await;
    for (tools, job, why) in [
        (
            &tools,
            power("Attic"),
            "The lights did not change: the Hue bridge does not know this room or scene.",
        ),
        (
            &no_tools(),
            album(),
            "Spotify did not play this: no device.",
        ),
    ] {
        assert_eq!(
            desktops.press(tools, job, Some("a")).await,
            (Ended::Failed(said(why)), vec![said("a")])
        );
    }
}

/// The desktop apps wait 30 s and then say that nobody answered.
#[tokio::test]
async fn all_places_together_have_one_limit() {
    let ms = Duration::from_millis;
    assert!(LIMITS.total < Duration::from_secs(30));
    assert!(LIMITS.album + LIMITS.reply <= LIMITS.total);

    let dir = Scratch::new();
    let desks = vec![desk("a", 1, false), desk("b", 2, false)];
    let mut desktops = Desktops::new(desks, |_| None).await;
    desktops.limits = Limits {
        album: ms(1000),
        lights: ms(1000),
        reply: ms(200),
        total: ms(3000),
        least: ms(1000),
    };
    // The server and `a` use up so much that `b` is not asked any more.
    let started = Instant::now();
    let (ended, asked) = desktops
        .press(&tools_in(dir.path()), power("Cellar"), Some("phone"))
        .await;
    let took = started.elapsed();
    assert!(matches!(ended, Ended::Failed(_)), "{ended:?}");
    assert_eq!(asked, vec![said("a")]);
    assert!(took >= ms(2000) && took < LIMITS.lights, "{took:?}");
}

#[tokio::test]
async fn music_that_may_still_start_is_not_started_elsewhere() {
    static ANSWERS: AtomicBool = AtomicBool::new(false);
    fn slow(id: &str) -> Option<NodeRpcResult> {
        match id {
            "a" => ANSWERS
                .load(Ordering::SeqCst)
                .then(|| Failure::TimedOut.into_result()),
            _ => Some(NodeRpcResult::Ok),
        }
    }
    let mut desktops = Desktops::new(vec![desk("a", 1, false), desk("b", 2, false)], slow).await;
    desktops.limits.album = Duration::from_millis(300);
    desktops.limits.lights = Duration::from_millis(300);
    desktops.limits.reply = Duration::from_millis(200);
    // The desktop says so itself, or says nothing.
    for answers in [false, true] {
        ANSWERS.store(answers, Ordering::SeqCst);
        *desktops.lights.lock().await = None;
        assert_eq!(
            desktops.press(&no_tools(), album(), Some("phone")).await,
            (
                Ended::Failed(said(
                    "Spotify on a-name did not answer in time. The album may still start. \
                     If not, check that Spotify is signed in there."
                )),
                vec![said("a")]
            )
        );
        assert_eq!(
            desktops
                .press(&no_tools(), power("Study"), Some("phone"))
                .await,
            (Ended::Done(String::new()), vec![said("a"), said("b")])
        );
    }
}

/// Two computers that are away, and a locked one at home.
#[tokio::test]
async fn lights_find_the_desktop_at_home_and_remember_it() {
    let desks = vec![
        desk("mac", 1, false),
        desk("laptop", 2, false),
        desk("home", 900, true),
    ];
    let mut desktops = Desktops::new(desks, |id| {
        Some(match id {
            "home" => NodeRpcResult::Ok,
            _ => Failure::Said(said("no bridge")).into_result(),
        })
    })
    .await;
    for asked in [&["mac", "laptop", "home"][..], &["home"]] {
        let (ended, tried) = desktops
            .press(&no_tools(), power("Study"), Some("mac"))
            .await;
        assert_eq!(ended, Ended::Done(String::new()));
        assert_eq!(tried, asked);
    }
    // It says nothing about music.
    let (_, tried) = desktops.press(&no_tools(), album(), Some("mac")).await;
    assert_eq!(tried[0], "mac");
}

#[tokio::test]
async fn lights_change_in_the_order_of_the_presses() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Scratch::new();
    let calls = dir.path().join("calls");
    let tool = dir.path().join("slow-on");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *--on*) sleep 0.5;; esac\necho \"$4\" >> '{}'\n",
        calls.display()
    );
    std::fs::write(&tool, script).unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o700)).unwrap();
    let tools = Tools {
        lights: tool.to_string_lossy().into_owned(),
        ..no_tools()
    };
    let mut desktops = Desktops::new(Vec::new(), |_| None).await;
    let asked = Asked {
        turn_id: 7,
        conversation_id: 5,
        device_id: None,
    };
    let off = || {
        Job::SetLights(LightChange::Power {
            room: said("Study"),
            on: false,
        })
    };
    async fn both(desktops: &Desktops, tools: &Tools, off: Job, asked: &Asked) -> (Ended, Ended) {
        let (limits, nodes, lights) = (&desktops.limits, &desktops.nodes, &desktops.lights);
        tokio::join!(
            carry_out_within(limits, nodes, lights, tools, power("Study"), asked),
            carry_out_within(limits, nodes, lights, tools, off, asked)
        )
    }
    let done = || Ended::Done(String::new());
    let ended = both(&desktops, &tools, off(), &asked).await;
    assert_eq!(ended, (done(), done()));
    assert_eq!(calls_in(dir.path()), "--on\n--off\n");

    // Waiting counts, and a job without enough time for it changes nothing.
    desktops.limits.total = desktops.limits.lights + desktops.limits.reply;
    desktops.limits.total += Duration::from_millis(100);
    let (on, off) = both(&desktops, &tools, off(), &asked).await;
    assert_eq!(on, done());
    assert!(matches!(off, Ended::Failed(why) if why.contains("Nothing was changed")));
    assert_eq!(calls_in(dir.path()), "--on\n");
}

#[tokio::test]
async fn without_a_desktop_that_can_it_says_so() {
    let mut older = desk("older", 1, false);
    older.presence.capabilities = NodeCapabilities {
        exec: true,
        ..NodeCapabilities::default()
    };
    let mut desktops = Desktops::new(vec![older], |_| Some(NodeRpcResult::Ok)).await;
    for (job, message) in [
        (album(), "No connected computer can play this on Spotify."),
        (
            power("Study"),
            "No connected computer can control the lights.",
        ),
    ] {
        assert_eq!(
            desktops.press(&no_tools(), job, Some("older")).await,
            (Ended::Unavailable(said(message)), vec![])
        );
    }
    let bad = Job::PlayAlbum("--play".to_string());
    let (ended, asked) = desktops.press(&no_tools(), bad, None).await;
    assert!(matches!(ended, Ended::Failed(_)) && asked.is_empty());
}
