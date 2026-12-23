//! Hands notifications to the Mac app over `viewer.sock`. Compiled everywhere, so
//! that its tests run everywhere, but only used on a Mac.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

use crate::notify::compose;
use crate::present;
use crate::protocol::{NodePresentation, NotificationActionId as Action};

/// The app answers from its main thread, which can be busy drawing an answer.
const TIMEOUT: Duration = Duration::from_secs(2);
const MAX_VIEWER_CONTROL_REPLY_LINE: usize = 64 * 1024;
/// The app reads at most 64 KiB per line. Leaves room for the frame around the item.
const MAX_ITEM_BYTES: usize = 60 * 1024;
/// More than Notification Center ever shows.
const MAX_BODY_CHARS: usize = 2_000;

/// Whether the app is running and would show a notification.
pub async fn available() -> bool {
    match viewer_control_socket_path() {
        Ok(socket) => answers(&socket).await,
        Err(_) => false,
    }
}

async fn answers(socket: &Path) -> bool {
    send_viewer_control_frame(socket, &ViewerControlRequest::Ping, TIMEOUT)
        .await
        .is_ok()
}

pub async fn show(item: &NodePresentation) -> Result<(), String> {
    let socket = viewer_control_socket_path().map_err(|e| format!("{e:#}"))?;
    show_on(&socket, item).await
}

async fn show_on(socket: &Path, item: &NodePresentation) -> Result<(), String> {
    let item = fit(compose::complete_legacy(item.clone()));
    send_viewer_control_frame(
        socket,
        &ViewerControlRequest::PresentNotification { item },
        TIMEOUT,
    )
    .await
}

/// If the app is not running, nothing is up that would have to go.
pub async fn dismiss(conversation_id: u64, turn_id: Option<u64>) {
    let Ok(socket) = viewer_control_socket_path() else {
        return;
    };
    let frame = ViewerControlRequest::DismissNotification {
        conversation_id: Some(conversation_id),
        turn_id,
    };
    if let Err(e) = send_viewer_control_frame(&socket, &frame, TIMEOUT).await {
        tracing::debug!("dismissing a notification in the Mac app: {e}");
    }
}

/// Make it fit into one line of the control protocol. Copying part of an answer
/// would be worse than not offering it.
fn fit(mut item: NodePresentation) -> NodePresentation {
    let short_body = present::truncate(&item.body, MAX_BODY_CHARS);
    if item.text.is_empty() && short_body != item.body {
        item.text = std::mem::take(&mut item.body);
    }
    item.body = short_body;
    if serde_json::to_vec(&item).is_ok_and(|json| json.len() > MAX_ITEM_BYTES) {
        item.text.clear();
        item.actions.retain(|a| a.id != Action::Copy);
    }
    item
}

/// Resolve the macOS native viewer control socket path (`<runtime_dir>/viewer.sock`,
/// e.g. `/tmp/hey-computer-<uid>/viewer.sock` inside the `0700`-verified runtime dir).
fn viewer_control_socket_path() -> anyhow::Result<PathBuf> {
    Ok(crate::ipc::runtime_dir()?.join("viewer.sock"))
}

/// NDJSON control frame for the Mac app, see `ControlProtocol.swift`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ViewerControlRequest {
    Ping,
    PresentNotification {
        #[serde(flatten)]
        item: NodePresentation,
    },
    DismissNotification {
        conversation_id: Option<u64>,
        turn_id: Option<u64>,
    },
}

/// Single-line JSON reply returned by the viewer control socket (`{"ok":true}`
/// or `{"ok":false,"error":"..."}`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
struct ViewerControlReply {
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
}

/// Send one NDJSON control frame to `socket_path` and read one JSON reply line
/// within `timeout`, refusing symlinked sockets or non-private parent directories.
async fn send_viewer_control_frame(
    socket_path: &Path,
    frame: &ViewerControlRequest,
    timeout: Duration,
) -> Result<(), String> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    // SAFETY: geteuid cannot fail and touches no memory.
    let uid = unsafe { libc::geteuid() };
    if let Some(parent) = socket_path.parent() {
        let parent_meta = std::fs::symlink_metadata(parent)
            .map_err(|e| format!("stat viewer control dir {}: {e}", parent.display()))?;
        if parent_meta.file_type().is_symlink()
            || !parent_meta.file_type().is_dir()
            || parent_meta.uid() != uid
            || (parent_meta.mode() & 0o077) != 0
        {
            return Err(format!(
                "refusing unsafe viewer control directory {}",
                parent.display()
            ));
        }
    }
    let sock_meta = std::fs::symlink_metadata(socket_path)
        .map_err(|e| format!("stat viewer control socket {}: {e}", socket_path.display()))?;
    if sock_meta.file_type().is_symlink()
        || !sock_meta.file_type().is_socket()
        || sock_meta.uid() != uid
        || (sock_meta.mode() & 0o077) != 0
    {
        return Err(format!(
            "refusing unsafe viewer control socket {}",
            socket_path.display()
        ));
    }

    let mut payload =
        serde_json::to_vec(frame).map_err(|e| format!("encoding viewer control frame: {e}"))?;
    payload.push(b'\n');

    let exchange = async {
        let stream = UnixStream::connect(socket_path)
            .await
            .map_err(|e| format!("connecting to {}: {e}", socket_path.display()))?;
        let (read_half, mut write_half) = stream.into_split();
        write_half
            .write_all(&payload)
            .await
            .map_err(|e| format!("writing viewer control frame: {e}"))?;
        write_half
            .flush()
            .await
            .map_err(|e| format!("flushing viewer control frame: {e}"))?;

        let mut reader = BufReader::new(read_half);
        match crate::lines::read(&mut reader, MAX_VIEWER_CONTROL_REPLY_LINE)
            .await
            .map_err(|e| format!("reading viewer control reply: {e}"))?
        {
            crate::lines::Line::Text(line) => {
                let reply: ViewerControlReply = serde_json::from_str(line.trim())
                    .map_err(|e| format!("decoding viewer control reply: {e}"))?;
                if reply.ok {
                    Ok(())
                } else {
                    Err(reply
                        .error
                        .unwrap_or_else(|| "viewer control rejected request".to_string()))
                }
            }
            crate::lines::Line::Eof => {
                Err("viewer control socket closed without reply".to_string())
            }
            crate::lines::Line::TooLong(n) => {
                Err(format!("viewer control reply too long ({n} bytes)"))
            }
            crate::lines::Line::NotUtf8 => Err("viewer control reply was not UTF-8".to_string()),
        }
    };

    tokio::time::timeout(timeout, exchange).await.map_err(|_| {
        format!(
            "viewer control socket timed out after {}ms",
            timeout.as_millis()
        )
    })?
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::protocol::{
        NodePresentationKind as Kind, NodeUrgency as Urgency, NotificationAction,
    };

    fn temp_private_socket_dir(tag: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let name = format!("hc-{tag}-{:08x}", rand::random::<u32>());
        let tmp = std::env::temp_dir();
        let dir = if tmp.as_os_str().len() + name.len() + 24 > 96 {
            let short = PathBuf::from("/tmp").join(&name);
            if std::fs::create_dir_all(&short).is_ok() {
                short
            } else {
                let fallback = tmp.join(&name);
                let _ = std::fs::remove_dir_all(&fallback);
                std::fs::create_dir_all(&fallback).unwrap();
                fallback
            }
        } else {
            let candidate = tmp.join(&name);
            let _ = std::fs::remove_dir_all(&candidate);
            std::fs::create_dir_all(&candidate).unwrap();
            candidate
        };
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    fn bind_private_unix_listener(path: &Path) -> tokio::net::UnixListener {
        use std::os::unix::fs::PermissionsExt;
        let listener = tokio::net::UnixListener::bind(path).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        listener
    }

    /// Plays the Mac app: answers `replies.len()` requests and returns them.
    fn app(
        socket: &Path,
        replies: &'static [&'static str],
    ) -> tokio::task::JoinHandle<Vec<serde_json::Value>> {
        let listener = bind_private_unix_listener(socket);
        tokio::spawn(async move {
            let mut frames = Vec::new();
            for reply in replies {
                let (stream, _) = listener.accept().await.unwrap();
                let (read, mut write) = stream.into_split();
                let mut reader = BufReader::new(read);
                let crate::lines::Line::Text(line) =
                    crate::lines::read(&mut reader, 64 * 1024).await.unwrap()
                else {
                    panic!("expected one line that fits the limit of the app");
                };
                frames.push(serde_json::from_str(&line).unwrap());
                write.write_all(reply.as_bytes()).await.unwrap();
                write.write_all(b"\n").await.unwrap();
            }
            frames
        })
    }

    fn item(body: &str) -> NodePresentation {
        NodePresentation {
            title: "Build complete".to_string(),
            body: body.to_string(),
            urgency: Urgency::Low,
            conversation_id: Some(11),
            kind: Kind::Completion,
            actions: vec![NotificationAction {
                id: Action::Copy,
                label: "Copy".to_string(),
            }],
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn the_app_gets_the_whole_notification() {
        let dir = temp_private_socket_dir("vc-ok");
        let socket = dir.join("viewer.sock");
        let app = app(&socket, &[r#"{"ok":true}"#]);
        show_on(&socket, &item("All checks passed.")).await.unwrap();

        let frame = app.await.unwrap().remove(0);
        assert_eq!(frame["type"], "present_notification");
        assert_eq!(frame["title"], "Build complete");
        assert_eq!(frame["body"], "All checks passed.");
        assert_eq!(frame["urgency"], "low");
        assert_eq!(frame["kind"], "completion");
        assert_eq!(frame["conversation_id"], 11);
        assert_eq!(frame["actions"][0]["id"], "copy");
        assert_eq!(frame["actions"][0]["label"], "Copy");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn showing_fails_if_the_app_refuses_hangs_or_is_not_running() {
        let dir = temp_private_socket_dir("vc-fail");
        let missing = show_on(&dir.join("missing.sock"), &item("x")).await;
        assert!(missing.is_err());

        let refuses = dir.join("refuses.sock");
        let app = app(&refuses, &[r#"{"ok":false,"error":"not allowed"}"#]);
        let refused = show_on(&refuses, &item("x")).await;
        assert_eq!(refused.unwrap_err(), "not allowed");
        app.await.unwrap();

        // Bound, but nobody accepts.
        let hangs = dir.join("hangs.sock");
        let _listener = bind_private_unix_listener(&hangs);
        let ping = ViewerControlRequest::Ping;
        let hung = send_viewer_control_frame(&hangs, &ping, Duration::from_millis(100)).await;
        assert!(hung.unwrap_err().contains("timed out"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_app_is_available_while_it_answers() {
        let dir = temp_private_socket_dir("vc-ping");
        let socket = dir.join("viewer.sock");
        assert!(!answers(&socket).await);
        let app = app(&socket, &[r#"{"ok":true}"#]);
        assert!(answers(&socket).await);
        assert_eq!(app.await.unwrap()[0]["type"], "ping");
        assert!(!answers(&socket).await, "the socket file outlives the app");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_socket_others_could_have_made_is_refused() {
        let dir = temp_private_socket_dir("vc-unsafe");
        let real = dir.join("real.sock");
        let _real = bind_private_unix_listener(&real);
        let link = dir.join("link.sock");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let loose = dir.join("loose.sock");
        let _loose = bind_private_unix_listener(&loose);
        std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o644)).unwrap();

        let open_dir = dir.join("open");
        std::fs::create_dir_all(&open_dir).unwrap();
        std::fs::set_permissions(&open_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let in_open_dir = open_dir.join("viewer.sock");
        let _in_open_dir = bind_private_unix_listener(&in_open_dir);

        for socket in [link, loose, in_open_dir] {
            let error = show_on(&socket, &item("x")).await.unwrap_err();
            assert!(error.contains("refusing unsafe"), "{error}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_long_answer_is_shown_in_part_and_copied_whole_or_not_at_all() {
        let long = "ä".repeat(MAX_BODY_CHARS + 1);
        let fitted = fit(item(&long));
        assert!(fitted.body.chars().count() <= MAX_BODY_CHARS);
        assert_eq!(fitted.full_text(), long);
        assert!(fitted.has_action(Action::Copy));

        let huge = fit(item(&"ä".repeat(MAX_ITEM_BYTES)));
        assert!(!huge.has_action(Action::Copy) && huge.text.is_empty());
        assert!(serde_json::to_vec(&huge).unwrap().len() <= MAX_ITEM_BYTES);
    }
}
