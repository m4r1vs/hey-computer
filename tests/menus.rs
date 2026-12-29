//! The program `hey-computer-menus` as the shell runs it: events on its standard input, messages on
//! its standard output, and it has to end by itself. The menus are tested in `src/menus/`.
#![cfg(feature = "menus")]

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

struct Menu {
    dir: PathBuf,
    child: Child,
    events: Option<ChildStdin>,
    messages: BufReader<ChildStdout>,
}

impl Menu {
    fn open(name: &str, settings: &str) -> Self {
        // The program looks for the daemon itself, see `src/menus/test.rs`.
        if std::env::var_os("ISOLATED").is_none_or(|v| v != "1") {
            eprintln!("run this below scripts/menus-isolated.sh");
            std::process::exit(97);
        }
        let dir = std::env::temp_dir().join(format!("hc-menu-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.toml"), "").unwrap();
        let settings = settings.replace("DIR", dir.to_str().unwrap());
        std::fs::write(dir.join("settings.json"), settings).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_hey-computer-menus"))
            .args(["schedules", "--settings"])
            .arg(dir.join("settings.json"))
            .env("HOME", &dir)
            .env("XDG_RUNTIME_DIR", &dir)
            .env("HEY_COMPUTER_SOCKET", dir.join("nobody.sock"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Self {
            dir,
            events: child.stdin.take(),
            messages: BufReader::new(child.stdout.take().unwrap()),
            child,
        }
    }

    fn message(&mut self) -> serde_json::Value {
        let mut line = String::new();
        self.messages.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn send(&mut self, event: &str) {
        let events = self.events.as_mut().unwrap();
        events.write_all(event.as_bytes()).unwrap();
        events.write_all(b"\n").unwrap();
    }

    fn ends(mut self) {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success(), "{status}");
                break;
            }
            if start.elapsed() > Duration::from_secs(10) {
                self.child.kill().unwrap();
                panic!("the program does not end");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        std::fs::remove_dir_all(&self.dir).unwrap();
    }
}

const SETTINGS: &str = r#"{"config": "DIR/config.toml"}"#;

#[test]
fn a_menu_ends_with_its_window() {
    let mut menu = Menu::open("closed", SETTINGS);
    assert_eq!(menu.message()["view"]["id"], "schedules");
    menu.send(r#"{"opened":{"v":1,"features":["list"]}}"#);
    // Its input stays open, which must not keep it.
    menu.send(r#"{"closed":{"reason":"cancelled"}}"#);
    menu.ends();
}

#[test]
fn a_menu_ends_with_the_shell() {
    let mut menu = Menu::open("gone", SETTINGS);
    menu.message();
    menu.events = None;
    menu.ends();
}

#[test]
fn a_broken_configuration_is_said_in_the_window() {
    let mut menu = Menu::open("broken", r#"{"config": "DIR/missing.toml"}"#);
    assert_eq!(menu.message()["view"]["id"], "schedules");
    assert!(menu.message()["done"].is_object());
    let error = menu.message()["error"]["text"].to_string();
    assert!(error.contains("missing.toml"), "{error}");
    menu.send(r#"{"closed":{"reason":"cancelled"}}"#);
    menu.ends();
}
