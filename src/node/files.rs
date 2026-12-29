//! Files read and written on this workstation for the server
//! (`NodeRpc::{ReadFile, WriteFile}`), with the node's own `SEC-4` check and
//! metadata-only audit lines, as in `exec`.
//!
//! - A path is absolute or starts with `~/` and has no `..`. That keeps a
//!   request unambiguous; it is not a boundary, and neither is anything else
//!   here: the node reads and writes with its user's rights. What decides is
//!   the human turn, `node.allow_exec` and the capabilities: `file_read` or
//!   `file_write`, and `exec`, because a file can start a command.
//! - Files are opened with `O_NONBLOCK`, or a FIFO without a writer would hang
//!   the request, and the type is checked on the open descriptor.
//! - The size limit holds for the bytes read, not only for the size `stat`
//!   reports: files in `/proc` report 0.
//! - A write goes to a temporary file in the target's directory and appears
//!   under its name in one step. Without `overwrite` that step is `link(2)`,
//!   which fails when the name exists, so a file that appears meanwhile is
//!   never replaced. Filesystems without hard links (FAT) therefore take a
//!   push only with `overwrite`.
//! - Overwriting through a symlink replaces the file it points to and keeps
//!   the link, as an editor or `cp` would.

use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::config::NodeConfig;
use crate::protocol::{
    Actor, Base64Data, DIRECT_HUMAN_CODING_TURN_ID, MAX_HOST_FILE_BYTES, NodeErrorCode,
    NodeExecAuth, NodeRpcResult, base64_len,
};
use crate::server::nodes::path_sha256;
use crate::store::Lane;

const MAX_PATH_BYTES: usize = 4096;
const MAX_FILE_MODE: u32 = 0o777;

/// Why a file was not transferred. The message goes back to the agent, so it
/// may be specific; it is never logged.
#[derive(Debug)]
pub(crate) struct FileError {
    code: NodeErrorCode,
    pub(crate) message: String,
    /// Of the system, if that refused. It names no file, so a log can have it.
    pub(crate) kind: Option<io::ErrorKind>,
}

impl FileError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: NodeErrorCode::InvalidArgument,
            message: message.into(),
            kind: None,
        }
    }

    fn io(doing: &str, e: &io::Error) -> Self {
        Self {
            code: NodeErrorCode::Failed,
            message: format!("{doing}: {e}"),
            kind: Some(e.kind()),
        }
    }

    fn too_large() -> Self {
        Self::invalid(format!(
            "the file is larger than the limit of {MAX_HOST_FILE_BYTES} bytes"
        ))
    }
}

/// What to write and how ([`crate::protocol::NodeRpc::WriteFile`]).
pub struct WriteRequest {
    pub path: String,
    pub data_base64: Base64Data,
    pub overwrite: bool,
    pub create_dirs: bool,
    pub mode: Option<u32>,
}

/// Read one regular file for an interactive human thread turn.
pub async fn read_node_file(
    path: String,
    auth: &NodeExecAuth,
    cfg: &NodeConfig,
    device_id: &str,
) -> NodeRpcResult {
    let audit = FileAudit {
        event_type: "node.read_file",
        device_id,
        auth,
        path_sha256: path_sha256(&path),
    };
    if !cfg.capabilities.to_wire(cfg.allow_exec).file_read {
        return audit.deny_disabled("file_read");
    }
    if !is_human_thread_turn(auth) {
        return audit.deny_lane();
    }

    let done = tokio::task::spawn_blocking(move || {
        let path = resolve_path(&path)?;
        let bytes = read_regular_file(&path)?;
        Ok((
            bytes.len(),
            NodeRpcResult::FileData {
                path: path.to_string_lossy().into_owned(),
                size: bytes.len() as u64,
                sha256: hex::encode(Sha256::digest(&bytes)),
                data_base64: Base64Data::encode(&bytes),
            },
        ))
    })
    .await;
    audit.finish(done)
}

/// Write one file for an interactive human thread turn.
pub async fn write_node_file(
    req: WriteRequest,
    auth: &NodeExecAuth,
    cfg: &NodeConfig,
    device_id: &str,
) -> NodeRpcResult {
    let audit = FileAudit {
        event_type: "node.write_file",
        device_id,
        auth,
        path_sha256: path_sha256(&req.path),
    };
    if !cfg.capabilities.to_wire(cfg.allow_exec).file_write {
        return audit.deny_disabled("file_write");
    }
    if !is_human_thread_turn(auth) {
        return audit.deny_lane();
    }

    let done = tokio::task::spawn_blocking(move || {
        let path = resolve_path(&req.path)?;
        if req.data_base64.0.len() > base64_len(MAX_HOST_FILE_BYTES) {
            return Err(FileError::too_large());
        }
        let bytes = crate::browser::base64_decode(&req.data_base64.0)
            .map_err(|_| FileError::invalid("the file contents are not valid base64"))?;
        if bytes.len() > MAX_HOST_FILE_BYTES {
            return Err(FileError::too_large());
        }
        let written = write_file_atomic(&path, &bytes, req.overwrite, req.create_dirs, req.mode)?;
        Ok((
            bytes.len(),
            NodeRpcResult::FileWritten {
                path: written.to_string_lossy().into_owned(),
                size: bytes.len() as u64,
                sha256: hex::encode(Sha256::digest(&bytes)),
            },
        ))
    })
    .await;
    audit.finish(done)
}

/// Node-side `SEC-4`: a running human thread turn, and not the turn id that
/// stands for coding requests made without a turn.
pub(crate) fn is_human_thread_turn(auth: &NodeExecAuth) -> bool {
    auth.actor == Actor::Human
        && auth.lane == Lane::Thread
        && auth.turn_id > 0
        && auth.turn_id != DIRECT_HUMAN_CODING_TURN_ID
}

/// Expand `~/` and refuse what does not name one file unambiguously.
pub(crate) fn resolve_path(raw: &str) -> Result<PathBuf, FileError> {
    if raw.len() > MAX_PATH_BYTES {
        return Err(FileError::invalid(format!(
            "the path is longer than {MAX_PATH_BYTES} bytes"
        )));
    }
    let path = match raw.strip_prefix("~/") {
        Some(rest) => dirs::home_dir()
            .ok_or_else(|| FileError::invalid("this user has no home directory"))?
            .join(rest.trim_start_matches('/')),
        None => PathBuf::from(raw),
    };
    if !path.is_absolute() {
        return Err(FileError::invalid(
            "the path must be absolute or start with `~/`",
        ));
    }
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(FileError::invalid("the path must not contain `..`"));
    }
    // Drops `.` and trailing slashes, so that the last component is the name.
    let path: PathBuf = path.components().collect();
    if path.file_name().is_none() {
        return Err(FileError::invalid("the path does not name a file"));
    }
    Ok(path)
}

/// Read a regular file of at most [`MAX_HOST_FILE_BYTES`]. Also what
/// `mcp-hosts` reads a `local_path` with.
pub(crate) fn read_regular_file(path: &Path) -> Result<Vec<u8>, FileError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|e| FileError::io("opening the file", &e))?;
    let meta = file
        .metadata()
        .map_err(|e| FileError::io("checking the file", &e))?;
    if !meta.is_file() {
        return Err(FileError::invalid("the path is not a regular file"));
    }
    if meta.len() > MAX_HOST_FILE_BYTES as u64 {
        return Err(FileError::too_large());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_HOST_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| FileError::io("reading the file", &e))?;
    if bytes.len() > MAX_HOST_FILE_BYTES {
        return Err(FileError::too_large());
    }
    Ok(bytes)
}

/// Removes the temporary file on every way out. After a rename the name is
/// gone already.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Write `bytes` to `path` in one visible step and return the path written,
/// which differs from `path` when that is a symlink.
fn write_file_atomic(
    path: &Path,
    bytes: &[u8],
    overwrite: bool,
    create_dirs: bool,
    mode: Option<u32>,
) -> Result<PathBuf, FileError> {
    if mode.is_some_and(|m| m > MAX_FILE_MODE) {
        return Err(FileError::invalid("the mode must be at most 0777"));
    }
    let (target, old_mode) = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => {
            return Err(FileError::invalid(
                "the path is a directory; give the path of the file",
            ));
        }
        Ok(_) if !overwrite => return Err(already_exists()),
        Ok(_) => {
            let real = fs::canonicalize(path)
                .map_err(|e| FileError::io("following the existing path", &e))?;
            let meta =
                fs::metadata(&real).map_err(|e| FileError::io("checking the existing file", &e))?;
            if !meta.is_file() {
                return Err(FileError::invalid(
                    "the path exists and is not a regular file",
                ));
            }
            (real, Some(meta.permissions().mode() & MAX_FILE_MODE))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (path.to_path_buf(), None),
        Err(e) => return Err(FileError::io("checking the path", &e)),
    };

    let parent = target
        .parent()
        .ok_or_else(|| FileError::invalid("the path does not name a file"))?;
    if !parent.is_dir() {
        if !create_dirs {
            return Err(FileError::invalid(
                "the directory does not exist; set `create_dirs` to create it",
            ));
        }
        fs::create_dir_all(parent).map_err(|e| FileError::io("creating the directory", &e))?;
    }

    // A new file without a mode gets what the umask leaves of 0666, like any
    // other. With a mode, the contents stay private until it is set.
    let final_mode = mode.or(old_mode);
    let create_mode = if final_mode.is_some() { 0o600 } else { 0o666 };
    let temp = TempFile(parent.join(format!(".hc-{}.tmp", Uuid::new_v4().simple())));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(create_mode)
        .open(&temp.0)
        .map_err(|e| FileError::io("creating the file", &e))?;
    file.write_all(bytes)
        .map_err(|e| FileError::io("writing the file", &e))?;
    if let Some(mode) = final_mode {
        file.set_permissions(Permissions::from_mode(mode))
            .map_err(|e| FileError::io("setting the mode", &e))?;
    }
    file.sync_all()
        .map_err(|e| FileError::io("writing the file", &e))?;

    if overwrite {
        fs::rename(&temp.0, &target).map_err(|e| FileError::io("replacing the file", &e))?;
    } else {
        fs::hard_link(&temp.0, &target).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                already_exists()
            } else {
                FileError::io("naming the new file", &e)
            }
        })?;
    }
    Ok(target)
}

fn already_exists() -> FileError {
    FileError::invalid("the path already exists; set `overwrite` to replace it")
}

/// One metadata-only audit line per request (`SEC-10`): sizes and a hash of
/// the path, never the path or the contents.
struct FileAudit<'a> {
    event_type: &'static str,
    device_id: &'a str,
    auth: &'a NodeExecAuth,
    path_sha256: String,
}

impl FileAudit<'_> {
    fn deny_disabled(&self, capability: &str) -> NodeRpcResult {
        self.emit("denied_disabled", 0);
        NodeRpcResult::Error {
            code: NodeErrorCode::UnsupportedCapability,
            message: format!("{capability} is disabled on this host node"),
        }
    }

    fn deny_lane(&self) -> NodeRpcResult {
        self.emit("denied_unauthorized_lane", 0);
        NodeRpcResult::Error {
            code: NodeErrorCode::UnauthorizedLane,
            message: "node file access requires an interactive human thread turn".to_string(),
        }
    }

    fn finish(
        &self,
        done: Result<Result<(usize, NodeRpcResult), FileError>, tokio::task::JoinError>,
    ) -> NodeRpcResult {
        match done {
            Ok(Ok((bytes, result))) => {
                self.emit("ok", bytes);
                result
            }
            Ok(Err(e)) => {
                self.emit(
                    if e.code == NodeErrorCode::InvalidArgument {
                        "invalid_argument"
                    } else {
                        "io_error"
                    },
                    0,
                );
                NodeRpcResult::Error {
                    code: e.code,
                    message: e.message,
                }
            }
            Err(_) => {
                self.emit("task_failed", 0);
                NodeRpcResult::Error {
                    code: NodeErrorCode::Failed,
                    message: "the file task failed".to_string(),
                }
            }
        }
    }

    fn emit(&self, outcome: &str, bytes: usize) {
        tracing::info!(
            target: "hey_computer::audit",
            event_type = self.event_type,
            device_id = %self.device_id,
            turn_id = self.auth.turn_id,
            conversation_id = self.auth.conversation_id,
            actor = match self.auth.actor {
                Actor::Human => "human",
                Actor::Automated => "automated",
            },
            lane = self.auth.lane.as_str(),
            outcome = outcome,
            path_sha256 = %self.path_sha256,
            bytes = bytes,
            "node file audit"
        );
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStrExt;
    use std::time::Duration;

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("hc-files-{}", Uuid::new_v4().simple()));
            fs::create_dir_all(&dir).unwrap();
            Self(fs::canonicalize(dir).unwrap())
        }

        fn path(&self, name: &str) -> String {
            self.0.join(name).to_str().unwrap().to_string()
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn human_auth() -> NodeExecAuth {
        NodeExecAuth {
            turn_id: 42,
            conversation_id: 7,
            actor: Actor::Human,
            lane: Lane::Thread,
        }
    }

    fn write_request(path: String, bytes: &[u8]) -> WriteRequest {
        WriteRequest {
            path,
            data_base64: Base64Data::encode(bytes),
            overwrite: false,
            create_dirs: false,
            mode: None,
        }
    }

    async fn read(path: &str) -> NodeRpcResult {
        read_node_file(
            path.to_string(),
            &human_auth(),
            &NodeConfig::default(),
            "dev-1",
        )
        .await
    }

    async fn write(req: WriteRequest) -> NodeRpcResult {
        write_node_file(req, &human_auth(), &NodeConfig::default(), "dev-1").await
    }

    #[track_caller]
    fn assert_code(result: &NodeRpcResult, expected: NodeErrorCode) {
        match result {
            NodeRpcResult::Error { code, .. } => assert_eq!(*code, expected, "{result:?}"),
            other => panic!("expected {expected:?}, got {other:?}"),
        }
    }

    fn mode_of(path: &str) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn paths_are_absolute_or_home_and_never_climb() {
        let home = dirs::home_dir().unwrap();
        assert_eq!(resolve_path("~/a/b.txt").unwrap(), home.join("a/b.txt"));
        assert_eq!(resolve_path("~//etc/x").unwrap(), home.join("etc/x"));
        assert_eq!(
            resolve_path("/tmp/./a//b/").unwrap(),
            PathBuf::from("/tmp/a/b")
        );
        for bad in [
            "",
            "a.txt",
            "./a.txt",
            "~",
            "~root/a",
            "/",
            "/tmp/../etc/passwd",
            "~/../x",
            "/tmp/..",
        ] {
            assert!(resolve_path(bad).is_err(), "{bad:?} must be refused");
        }
        assert!(resolve_path(&format!("/{}", "a".repeat(MAX_PATH_BYTES))).is_err());
    }

    #[tokio::test]
    async fn reads_only_bounded_regular_files_and_never_blocks_on_a_fifo() {
        let dir = Scratch::new();
        let file = dir.path("a.bin");
        fs::write(&file, b"\x00\xffdata").unwrap();
        match read(&file).await {
            NodeRpcResult::FileData {
                path,
                size,
                sha256,
                data_base64,
            } => {
                assert_eq!(path, file);
                assert_eq!(size, 6);
                assert_eq!(sha256, hex::encode(Sha256::digest(b"\x00\xffdata")));
                assert_eq!(data_base64, Base64Data::encode(b"\x00\xffdata"));
            }
            other => panic!("expected FileData, got {other:?}"),
        }

        assert_code(&read(&dir.path("missing")).await, NodeErrorCode::Failed);
        assert_code(
            &read(dir.0.to_str().unwrap()).await,
            NodeErrorCode::InvalidArgument,
        );

        let fifo = dir.path("fifo");
        let c_path = std::ffi::CString::new(Path::new(&fifo).as_os_str().as_bytes()).unwrap();
        // SAFETY: `c_path` is a valid NUL-terminated string.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        let result = tokio::time::timeout(Duration::from_secs(5), read(&fifo))
            .await
            .expect("a FIFO without a writer must not block the read");
        assert_code(&result, NodeErrorCode::InvalidArgument);
        let mut over_fifo = write_request(fifo.clone(), b"x");
        over_fifo.overwrite = true;
        assert_code(&write(over_fifo).await, NodeErrorCode::InvalidArgument);

        // Sparse, so nothing of this size is written or, if refused in time, read.
        let big = dir.path("big");
        let f = fs::File::create(&big).unwrap();
        f.set_len(MAX_HOST_FILE_BYTES as u64).unwrap();
        assert!(matches!(read(&big).await, NodeRpcResult::FileData { .. }));
        f.set_len(MAX_HOST_FILE_BYTES as u64 + 1).unwrap();
        assert_code(&read(&big).await, NodeErrorCode::InvalidArgument);
    }

    /// `stat` says 0 for files in `/proc`; the contents still count.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn reads_files_whose_reported_size_is_zero() {
        match read("/proc/self/status").await {
            NodeRpcResult::FileData { size, .. } => assert!(size > 0),
            other => panic!("expected FileData, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn writes_refuse_existing_names_and_missing_directories_unless_asked() {
        let dir = Scratch::new();
        let file = dir.path("a.txt");
        match write(write_request(file.clone(), b"one")).await {
            NodeRpcResult::FileWritten { path, size, sha256 } => {
                assert_eq!(path, file);
                assert_eq!(size, 3);
                assert_eq!(sha256, hex::encode(Sha256::digest(b"one")));
            }
            other => panic!("expected FileWritten, got {other:?}"),
        }

        assert_code(
            &write(write_request(file.clone(), b"two")).await,
            NodeErrorCode::InvalidArgument,
        );
        assert_eq!(fs::read(&file).unwrap(), b"one");

        // An overwrite keeps the mode unless one is given.
        fs::set_permissions(&file, Permissions::from_mode(0o640)).unwrap();
        let mut again = write_request(file.clone(), b"two");
        again.overwrite = true;
        assert!(matches!(
            write(again).await,
            NodeRpcResult::FileWritten { .. }
        ));
        assert_eq!(fs::read(&file).unwrap(), b"two");
        assert_eq!(mode_of(&file), 0o640);

        let nested = dir.path("x/y/run.sh");
        assert_code(
            &write(write_request(nested.clone(), b"#!/bin/sh\n")).await,
            NodeErrorCode::InvalidArgument,
        );
        assert!(!dir.0.join("x").exists());
        let mut with_dirs = write_request(nested.clone(), b"#!/bin/sh\n");
        with_dirs.create_dirs = true;
        with_dirs.mode = Some(0o755);
        assert!(matches!(
            write(with_dirs).await,
            NodeRpcResult::FileWritten { .. }
        ));
        assert_eq!(mode_of(&nested), 0o755);

        let mut setuid = write_request(dir.path("setuid"), b"x");
        setuid.mode = Some(0o4755);
        assert_code(&write(setuid).await, NodeErrorCode::InvalidArgument);
        let mut on_dir = write_request(dir.path("x"), b"x");
        on_dir.overwrite = true;
        assert_code(&write(on_dir).await, NodeErrorCode::InvalidArgument);
        let mut garbage = write_request(dir.path("garbage"), b"");
        garbage.data_base64 = Base64Data("!!!!".to_string());
        assert_code(&write(garbage).await, NodeErrorCode::InvalidArgument);
        let too_big = write_request(dir.path("big"), &vec![0; MAX_HOST_FILE_BYTES + 1]);
        assert_code(&write(too_big).await, NodeErrorCode::InvalidArgument);

        assert_eq!(dir.names(), ["a.txt", "x"], "no temporary file may remain");
    }

    #[tokio::test]
    async fn overwriting_a_symlink_replaces_its_target_and_keeps_the_link() {
        let dir = Scratch::new();
        let (real, link) = (dir.path("real"), dir.path("link"));
        fs::write(&real, b"old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        assert_code(
            &write(write_request(link.clone(), b"new")).await,
            NodeErrorCode::InvalidArgument,
        );
        let mut req = write_request(link.clone(), b"new");
        req.overwrite = true;
        assert!(matches!(
            write(req).await,
            NodeRpcResult::FileWritten { path, .. } if path == real
        ));
        assert_eq!(fs::read(&real).unwrap(), b"new");
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());

        // A dangling link is an existing name, too.
        let dangling = dir.path("dangling");
        std::os::unix::fs::symlink(dir.path("nowhere"), &dangling).unwrap();
        assert_code(
            &write(write_request(dangling, b"x")).await,
            NodeErrorCode::InvalidArgument,
        );
        assert!(!dir.0.join("nowhere").exists());
    }

    /// Only one of many writers may create the name; a check followed by a
    /// rename would let several succeed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_writes_without_overwrite_create_the_file_once() {
        let dir = Scratch::new();
        let file = dir.path("once");
        let writers: Vec<_> = (0..16u8)
            .map(|i| tokio::spawn(write(write_request(file.clone(), &[i; 4096]))))
            .collect();
        let mut winner = None;
        for (i, writer) in writers.into_iter().enumerate() {
            if matches!(writer.await.unwrap(), NodeRpcResult::FileWritten { .. }) {
                assert_eq!(winner.replace(i), None, "two writers created the file");
            }
        }
        let winner = winner.expect("one writer creates the file") as u8;
        assert_eq!(fs::read(&file).unwrap(), [winner; 4096]);
        assert_eq!(dir.names(), ["once"]);
    }

    #[tokio::test]
    async fn capabilities_and_sec4_are_checked_before_the_file_is_touched() {
        let dir = Scratch::new();
        let file = dir.path("a.txt");
        fs::write(&file, b"secret").unwrap();
        let new = dir.path("new.txt");
        let on = NodeConfig::default();

        let bad = |change: fn(&mut NodeExecAuth)| {
            let mut auth = human_auth();
            change(&mut auth);
            auth
        };
        for auth in [
            bad(|a| a.actor = Actor::Automated),
            bad(|a| a.lane = Lane::Restricted),
            bad(|a| a.lane = Lane::Caller),
            bad(|a| a.lane = Lane::Automated),
            bad(|a| a.turn_id = 0),
            NodeExecAuth::direct_human_coding(),
        ] {
            assert_code(
                &read_node_file(file.clone(), &auth, &on, "dev-1").await,
                NodeErrorCode::UnauthorizedLane,
            );
            assert_code(
                &write_node_file(write_request(new.clone(), b"x"), &auth, &on, "dev-1").await,
                NodeErrorCode::UnauthorizedLane,
            );
        }

        let no_exec = NodeConfig {
            allow_exec: false,
            ..NodeConfig::default()
        };
        let mut off = NodeConfig::default();
        off.capabilities.file_read = false;
        off.capabilities.file_write = false;
        let mut no_commands = NodeConfig::default();
        no_commands.capabilities.exec = false;
        for cfg in [&no_exec, &no_commands, &off] {
            assert_code(
                &read_node_file(file.clone(), &human_auth(), cfg, "dev-1").await,
                NodeErrorCode::UnsupportedCapability,
            );
            assert_code(
                &write_node_file(
                    write_request(new.clone(), b"x"),
                    &human_auth(),
                    cfg,
                    "dev-1",
                )
                .await,
                NodeErrorCode::UnsupportedCapability,
            );
        }
        assert_eq!(dir.names(), ["a.txt"]);
    }
}
