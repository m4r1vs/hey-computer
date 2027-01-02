//! The voice: what `npu-dictate` says about a hold of the key, and what it is told.
//!
//! One thread waits at its socket for the whole life of the program. The key belongs to nobody while the
//! screen is locked, so such a hold is never told further.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::sync::mpsc::UnboundedSender;

use crate::viewer_core::voice::{HoldEvent, What};

/// Between two looks for an `npu-dictate` that is not there.
const AGAIN: Duration = Duration::from_secs(2);
/// For an answer of the compositor or of `npu-dictate`.
const PATIENCE: Duration = Duration::from_millis(200);

pub enum Feed {
    /// Nobody listens to the key any more.
    Lost,
    Hold(HoldEvent),
}

pub fn socket() -> Option<PathBuf> {
    Some(crate::ipc::runtime_dir().ok()?.join("npu-dictate.sock"))
}

pub fn listen(socket: PathBuf, tell: UnboundedSender<Feed>) {
    std::thread::spawn(move || {
        while !tell.is_closed() {
            if let Ok(stream) = UnixStream::connect(&socket) {
                let ended = follow(stream, &tell);
                tracing::debug!("the feed of npu-dictate ended: {ended:?}");
                let _ = tell.send(Feed::Lost);
            }
            std::thread::sleep(AGAIN);
        }
    });
}

fn follow(mut stream: UnixStream, tell: &UnboundedSender<Feed>) -> io::Result<()> {
    stream.write_all(b"feed\n")?;
    let mut ignored = None;
    for line in BufReader::new(stream).lines() {
        let Ok(event) = serde_json::from_str::<HoldEvent>(&line?) else {
            continue;
        };
        if event.what == What::Down {
            ignored = is_locked().then_some(event.id);
        }
        if ignored != Some(event.id) && tell.send(Feed::Hold(event)).is_err() {
            break;
        }
    }
    Ok(())
}

/// Throws the words of this hold away.
pub fn cancel() {
    let Some(socket) = socket() else { return };
    std::thread::spawn(move || {
        let said = (|| {
            let mut stream = UnixStream::connect(&socket)?;
            stream.set_read_timeout(Some(PATIENCE))?;
            stream.write_all(b"cancel\n")?;
            let mut said = String::new();
            BufReader::new(stream).read_line(&mut said)?;
            io::Result::Ok(said)
        })();
        tracing::debug!("npu-dictate cancel: {said:?}");
    });
}

/// From the compositor, so it is right with any lock screen.
fn is_locked() -> bool {
    let ask = || {
        let hyprland = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
        let runtime = crate::ipc::runtime_dir().ok()?;
        let socket = runtime.join("hypr").join(hyprland).join(".socket.sock");
        says_locked(&socket).ok()
    };
    ask().unwrap_or(false)
}

fn says_locked(socket: &Path) -> io::Result<bool> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.write_all(b"j/locked")?;
    let mut said = String::new();
    stream.read_to_string(&mut said)?;
    let said: serde_json::Value = serde_json::from_str(&said)?;
    let locked = &said["locked"];
    Ok(locked.as_bool() == Some(true) || locked.as_str() == Some("true"))
}
