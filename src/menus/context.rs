//! What a question is about if nobody says it: the files that a yazi on the visible workspace
//! points at.
//!
//! Each yazi writes its `YAZI_ID` into `$XDG_RUNTIME_DIR/hey-computer-yazi/<pid>` when it starts,
//! through its plugin `hc-context`. Hyprland says which windows are on the focused monitor and tmux
//! which panes are in them. The yazi below the window that was used last is asked for its
//! selection, and its plugin writes the answer into a FIFO. All of that only reads, and every step
//! can fail: then there is no context, and that is no error.
//!
//! A question takes at most seven files along, as much as the daemon takes. What does not fit, and
//! what is in a directory, is described in one more, the manifest.

use std::ffi::{CString, OsStr};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe;
use tokio::process::Command;

use super::settings::Settings;
use super::text::{fill, trunc};
use crate::attachments::{
    MAX_ATTACHMENTS, MAX_FILE_BYTES, MAX_IMAGE_BYTES, MAX_TOTAL_RAW_BYTES, detect_image_mime,
    text_mime_for_path,
};
use crate::config::normalize_lexical;
use crate::copy;
use crate::protocol::AttachmentKind;

/// For each program that is asked.
const LIMIT: Duration = Duration::from_secs(1);
/// From when yazi was told to answer until it has.
const ANSWER: Duration = Duration::from_millis(400);
/// A longer answer is not one.
const MAX_ANSWER: usize = 1 << 20;
/// Of Hey Computer itself, which nobody asks about.
const OWN_WORKSPACE: &str = "special:hey_computer";
/// How far up a process is searched for its window.
const MAX_PARENTS: usize = 16;
/// Of a directory, as the first page of `ls`.
const LISTED: usize = 60;
const LISTINGS: usize = 3;
/// The paths in the manifest, so that it stays a file that the daemon takes.
const MAX_PATHS: usize = MAX_FILE_BYTES / 4;
/// The longest name in the field.
const MAX_NAME: usize = 48;

/// Where the processes and their sockets are.
#[derive(Debug, Clone)]
pub struct Places {
    pub runtime: PathBuf,
    pub proc: PathBuf,
    /// `TMUX_TMPDIR`, which the service of the shell does not have.
    pub tmux: Option<PathBuf>,
}

impl Places {
    pub fn here() -> io::Result<Self> {
        Ok(Self {
            runtime: crate::ipc::runtime_dir().map_err(io::Error::other)?,
            proc: "/proc".into(),
            tmux: crate::coding::resolve_tmux_tmpdir(),
        })
    }
}

/// The private directory of one question, for copies of its files. It goes with this value, so that
/// has to live until the daemon has read them.
#[derive(Debug)]
pub struct Folder(PathBuf);

impl Folder {
    pub fn new(runtime: &Path) -> io::Result<Self> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let all = runtime.join("hey-computer").join("menus");
        let private = |dir: &Path| {
            let mut builder = std::fs::DirBuilder::new();
            builder.mode(0o700).recursive(dir == all).create(dir)
        };
        private(&all)?;
        sweep(&all);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = all.join(format!("{}-{count}", std::process::id()));
        private(&dir)?;
        Ok(Self(dir))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Copies a file, which its owner may delete at any time, under its own name. `number` is
    /// another one for each. The error is what a person reads. What the daemon would refuse is one
    /// too, because that would only come after the question was typed, and name the copy.
    pub fn take(
        &self,
        number: usize,
        path: &Path,
        kind: AttachmentKind,
    ) -> Result<PathBuf, String> {
        let limit = match kind {
            AttachmentKind::File => MAX_FILE_BYTES,
            AttachmentKind::Image => MAX_IMAGE_BYTES,
        };
        let name = path.file_name().unwrap_or(path.as_os_str());
        let shown = trunc(&name.to_string_lossy(), MAX_NAME);
        let copied = (|| {
            // A FIFO would never open otherwise.
            let from = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(path)?;
            let meta = from.metadata()?;
            if !meta.is_file() {
                return Err(io::Error::other("this is not a file"));
            }
            let mut content = Vec::new();
            // It may grow meanwhile
            from.take(limit as u64 + 1).read_to_end(&mut content)?;
            if content.len() > limit {
                let limit = match limit >> 20 {
                    0 => format!("{} KiB", limit >> 10),
                    mib => format!("{mib} MiB"),
                };
                return Err(io::Error::other(format!("larger than {limit}")));
            }
            let problem = match kind {
                _ if content.is_empty() => Some("this file is empty"),
                AttachmentKind::Image if detect_image_mime(&content).is_none() => {
                    Some("not a PNG, JPEG, WebP or GIF image")
                }
                AttachmentKind::File
                    if content.contains(&0) || std::str::from_utf8(&content).is_err() =>
                {
                    Some("this is not a text file")
                }
                _ => None,
            };
            if let Some(problem) = problem {
                return Err(io::Error::other(problem));
            }
            let dir = self.0.join(number.to_string());
            std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
            let to = dir.join(name);
            private_file(&to)?.write_all(&content)?;
            Ok(to)
        })();
        copied.map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => format!("{shown} is not there any more"),
            io::ErrorKind::PermissionDenied => format!("{shown} cannot be read"),
            _ => format!("{shown}: {error}"),
        })
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn private_file(path: &Path) -> io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// Removes what a menu left that was killed.
fn sweep(all: &Path) {
    for entry in std::fs::read_dir(all).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let pid = name.to_str().and_then(|name| name.split_once('-'));
        if let Some(pid) = pid.and_then(|(pid, _)| pid.parse::<u32>().ok())
            && !Path::new(&format!("/proc/{pid}")).exists()
        {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// What the question takes along.
#[derive(Debug)]
pub struct Context {
    /// The manifest is the first one, if there is one.
    pub files: Vec<PathBuf>,
    pub images: Vec<PathBuf>,
    pub placeholder: String,
    /// Has the manifest in it.
    _folder: Folder,
}

/// Asks everybody. Without `hyprctl` or `ya` in the settings there is nobody.
pub async fn find(settings: &Settings, places: &Places) -> Option<Context> {
    let (hyprctl, ya) = (settings.hyprctl.as_deref()?, settings.ya.as_deref()?);
    let yazis = yazis(places);
    if yazis.is_empty() {
        return None;
    }
    let hyprland = |what: &str| {
        let mut command = Command::new(hyprctl);
        command.args([what, "-j"]);
        output(command)
    };
    let (monitors, clients) = tokio::join!(hyprland("monitors"), hyprland("clients"));
    let windows = windows(&monitors?, &clients?)?;
    if windows.is_empty() {
        return None;
    }
    let tmux = match settings.tmux.as_deref() {
        Some(tmux) => Tmux::ask(tmux, places).await,
        None => Tmux::default(),
    };
    let id = shown(&windows, &yazis, &tmux, |pid| parent(&places.proc, pid))?;
    let folder = Folder::new(&places.runtime).ok()?;
    let snapshot = snapshot(ya, id, &folder).await?;
    let gathered = tokio::task::spawn_blocking(move || gather(&snapshot, folder));
    gathered.await.ok().flatten()
}

/// The output of a program that worked.
async fn output(mut command: Command) -> Option<String> {
    command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(LIMIT, command.output()).await;
    let output = output.ok()?.ok().filter(|output| output.status.success())?;
    String::from_utf8(output.stdout).ok()
}

/// The pid and the id of every yazi that runs. Files of others are removed, as nobody else does.
fn yazis(places: &Places) -> Vec<(u32, String)> {
    let mut live = Vec::new();
    let registered = std::fs::read_dir(places.runtime.join("hey-computer-yazi"));
    for entry in registered.into_iter().flatten().flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let pid = name.to_str().and_then(|name| name.parse::<u32>().ok());
        let is_yazi = |pid: &u32| {
            let comm = std::fs::read_to_string(places.proc.join(pid.to_string()).join("comm"));
            comm.is_ok_and(|comm| comm.trim_end() == "yazi")
        };
        let Some(pid) = pid.filter(is_yazi) else {
            let _ = std::fs::remove_file(entry.path());
            continue;
        };
        let id = std::fs::read_to_string(entry.path()).unwrap_or_default();
        if !id.trim().is_empty() {
            live.push((pid, id.trim().to_string()));
        }
    }
    live
}

fn parent(proc: &Path, pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(proc.join(pid.to_string()).join("status")).ok()?;
    let line = status.lines().find_map(|line| line.strip_prefix("PPid:"))?;
    line.trim().parse().ok()
}

fn descends(pid: u32, from: u32, parent: impl Fn(u32) -> Option<u32>) -> bool {
    let mut at = pid;
    for _ in 0..MAX_PARENTS {
        if at <= 1 {
            return false;
        }
        if at == from {
            return true;
        }
        match parent(at) {
            Some(above) if above != at => at = above,
            _ => return false,
        }
    }
    false
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Workspace {
    id: i64,
    name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Monitor {
    focused: bool,
    active_workspace: Workspace,
    special_workspace: Workspace,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Client {
    mapped: bool,
    hidden: bool,
    pid: i64,
    workspace: Workspace,
    #[serde(rename = "focusHistoryID")]
    focus: i64,
}

/// The windows on the focused monitor by their process, the last used one first.
fn windows(monitors: &str, clients: &str) -> Option<Vec<u32>> {
    let monitors: Vec<Monitor> = serde_json::from_str(monitors).ok()?;
    let mut clients: Vec<Client> = serde_json::from_str(clients).ok()?;
    let focused = monitors.iter().find(|monitor| monitor.focused);
    let monitor = focused.or(monitors.first())?;
    let special = &monitor.special_workspace;
    let special = Some(special).filter(|special| special.name != OWN_WORKSPACE);
    let shown = [
        monitor.active_workspace.id,
        special.map_or(0, |special| special.id),
    ];
    clients.retain(|client| {
        let there = client.workspace.id != 0 && shown.contains(&client.workspace.id);
        there && client.mapped && !client.hidden
    });
    clients.sort_by_key(|client| client.focus);
    let pids = clients.iter().map(|client| client.pid);
    Some(
        pids.filter_map(|pid| u32::try_from(pid).ok().filter(|pid| *pid > 0))
            .collect(),
    )
}

/// The clients of tmux with the window each shows, and all panes with their windows.
#[derive(Debug, Default)]
struct Tmux {
    clients: Vec<(u32, String)>,
    panes: Vec<(String, bool, u32)>,
}

impl Tmux {
    async fn ask(tmux: &Path, places: &Places) -> Self {
        let command = |args: &[&str]| {
            let mut command = Command::new(tmux);
            command.args(args).env_remove("TMUX");
            if let Some(dir) = &places.tmux {
                command.env("TMUX_TMPDIR", dir);
            }
            command
        };
        let format = "#{client_pid} #{window_id}";
        let clients = output(command(&["list-clients", "-F", format])).await;
        let clients = clients.unwrap_or_default();
        // Without a client nobody sees a pane.
        if clients.trim().is_empty() {
            return Self::default();
        }
        let format = "#{window_id} #{pane_active} #{pane_pid}";
        let panes = output(command(&["list-panes", "-a", "-F", format])).await;
        Self::read(&clients, &panes.unwrap_or_default())
    }

    fn read(clients: &str, panes: &str) -> Self {
        let client = |line: &str| {
            let (pid, window) = line.split_once(' ')?;
            Some((pid.parse().ok()?, window.to_string()))
        };
        let pane = |line: &str| {
            let mut fields = line.split(' ');
            let (window, active, pid) = (fields.next()?, fields.next()?, fields.next()?);
            Some((window.to_string(), active == "1", pid.parse().ok()?))
        };
        Self {
            clients: clients.lines().filter_map(client).collect(),
            panes: panes.lines().filter_map(pane).collect(),
        }
    }
}

/// The yazi that the user sees: in the window that was used last, or in a pane of the tmux that is
/// in it, the active one before the others.
fn shown<'a>(
    windows: &[u32],
    yazis: &'a [(u32, String)],
    tmux: &Tmux,
    parent: impl Fn(u32) -> Option<u32>,
) -> Option<&'a str> {
    let below = |process: u32| {
        let found = yazis
            .iter()
            .find(|(pid, _)| descends(*pid, process, &parent));
        found.map(|(_, id)| id.as_str())
    };
    windows.iter().find_map(|window| {
        below(*window).or_else(|| {
            let clients = tmux.clients.iter();
            let mut clients = clients.filter(|(pid, _)| descends(*pid, *window, &parent));
            clients.find_map(|(_, showing)| {
                let pane = |wanted: bool| {
                    let panes = tmux.panes.iter();
                    let mut panes = panes
                        .filter(|(window, active, _)| window == showing && *active == wanted)
                        .map(|(_, _, pid)| *pid);
                    panes.find_map(below)
                };
                pane(true).or_else(|| pane(false))
            })
        })
    })
}

/// What yazi says about itself.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Snapshot {
    cwd: String,
    /// A list, but nothing selected can be an empty object, as Lua has only one kind of table.
    selected: Value,
    hovered: String,
}

impl Snapshot {
    /// All that is selected, else what is under the cursor, else the directory. What is no path,
    /// such as a file in an archive, only counts next to others.
    fn targets(&self) -> Vec<PathBuf> {
        let selected = self.selected.as_array().into_iter().flatten();
        let mut targets: Vec<&str> = selected.filter_map(Value::as_str).collect();
        if !targets.iter().any(|target| target.starts_with('/')) {
            let one = [self.hovered.as_str(), self.cwd.as_str()];
            targets = one
                .into_iter()
                .filter(|t| t.starts_with('/'))
                .take(1)
                .collect();
        }
        let clean = |target: &str| match target.starts_with('/') {
            true => normalize_lexical(Path::new(target)),
            false => target.into(),
        };
        targets.into_iter().map(clean).collect()
    }
}

async fn snapshot(ya: &Path, id: &str, folder: &Folder) -> Option<Snapshot> {
    let fifo = folder.path().join("reply.fifo");
    let name = CString::new(fifo.as_os_str().as_bytes()).ok()?;
    // SAFETY: the name is a string that lives until the call is over.
    if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } != 0 {
        return None;
    }
    // Also for writing, as there is no end of the input then before yazi has opened it.
    let mut answer = pipe::OpenOptions::new()
        .read_write(true)
        .open_receiver(&fifo)
        .ok()?;
    let read = async {
        let mut text = Vec::new();
        while text.len() < MAX_ANSWER {
            if answer.read_buf(&mut text).await.ok()? == 0 {
                break;
            }
            if let Ok(snapshot) = serde_json::from_slice(&text) {
                return Some(snapshot);
            }
        }
        None
    };
    tokio::pin!(read);
    let mut tell = Command::new(ya);
    tell.args(["emit-to", id, "plugin", "hc-context"])
        .arg(&fifo);
    tokio::select! {
        snapshot = &mut read => return snapshot,
        told = output(tell) => { told?; }
    }
    tokio::time::timeout(ANSWER, read).await.ok().flatten()
}

/// What of a path goes along with the question.
enum Kind {
    Directory,
    File,
    Image,
    /// Only its name.
    Left,
}

/// `room` is how many bytes more the daemon takes, 0 if it takes no more files.
fn look(path: &Path, room: usize) -> (Kind, String) {
    let unavailable = || (Kind::Left, "unavailable".to_string());
    let meta = Some(path).filter(|path| path.is_absolute());
    let Some(meta) = meta.and_then(|path| std::fs::metadata(path).ok()) else {
        return unavailable();
    };
    if meta.is_dir() {
        return (Kind::Directory, "directory".to_string());
    }
    if !meta.is_file() {
        return unavailable();
    }
    let size = usize::try_from(meta.len()).unwrap_or(usize::MAX);
    // All of what could go along, else only as much as says what it is
    let whole = size <= room.min(MAX_FILE_BYTES);
    let limit = if whole { MAX_FILE_BYTES } else { 4096 };
    let mut start = Vec::new();
    let opened = std::fs::File::open(path);
    let read = opened.and_then(|file| file.take(limit as u64).read_to_end(&mut start));
    let image = detect_image_mime(&start);
    let text = !start.contains(&0)
        && match std::str::from_utf8(&start) {
            Ok(_) => true,
            // Cut in the middle of a character
            Err(error) => !whole && error.error_len().is_none(),
        };
    let mime = match image {
        Some(mime) => mime,
        None if size == 0 => "inode/x-empty",
        None if read.is_err() => "unknown",
        None if text => text_mime_for_path(path),
        None => other_mime(path, &start),
    };
    let fits = read.is_ok() && !start.is_empty() && size <= room;
    let kind = match image {
        Some(_) if fits && size <= MAX_IMAGE_BYTES => Kind::Image,
        None if fits && whole && text => Kind::File,
        _ => Kind::Left,
    };
    let done = match kind {
        Kind::Left => "not inlined",
        _ => "attached",
    };
    (kind, format!("file: {mime}, {size} B, {done}"))
}

/// What a file is that is neither an image nor a text that can be sent, for the manifest.
fn other_mime(path: &Path, start: &[u8]) -> &'static str {
    // Some have no name that says it
    const STARTS: [(&[u8], &str); 8] = [
        (b"%PDF-", "application/pdf"),
        (b"PK\x03\x04", "application/zip"),
        (b"\x1f\x8b", "application/gzip"),
        (b"\x28\xb5\x2f\xfd", "application/zstd"),
        (b"\xfd7zXZ\0", "application/x-xz"),
        (b"SQLite format 3\0", "application/vnd.sqlite3"),
        (b"\x7fELF", "application/x-executable"),
        (b"OggS", "application/ogg"),
    ];
    let found = STARTS.iter().find(|(magic, _)| start.starts_with(magic));
    let found = found.map(|(_, mime)| *mime);
    // Another encoding than UTF-8
    if found.is_none() && !start.iter().any(|b| matches!(b, 0..=6 | 14..=26 | 28..=31)) {
        return text_mime_for_path(path);
    }
    let name = mime_guess::from_path(path).first_raw();
    let name = name.filter(|mime| !mime.starts_with("text/"));
    match found {
        // What is in these, only the name says
        None | Some("application/zip" | "application/ogg") => name.or(found),
        found => found,
    }
    .unwrap_or("application/octet-stream")
}

/// A name can have a line break in it, and then something that looks like a line of ours.
fn plain(path: &Path) -> String {
    let name = path.to_string_lossy();
    name.replace(|c: char| c.is_control(), "?")
}

/// Reads files, so not on a thread of the runtime.
fn gather(snapshot: &Snapshot, folder: Folder) -> Option<Context> {
    let targets = snapshot.targets();
    let first = targets.first()?;
    let (mut files, mut images) = (Vec::new(), Vec::new());
    let (mut paths, mut hidden) = (String::new(), 0);
    let mut directories = Vec::new();
    let mut whole = true;
    // The manifest needs a place and some bytes too
    let mut room = MAX_TOTAL_RAW_BYTES - MAX_FILE_BYTES;
    for path in &targets {
        if paths.len() >= MAX_PATHS {
            whole = false;
            hidden += 1;
            continue;
        }
        let full = files.len() + images.len() >= MAX_ATTACHMENTS - 1;
        let (kind, about) = look(path, if full { 0 } else { room });
        match kind {
            Kind::File => files.push(path.clone()),
            Kind::Image => images.push(path.clone()),
            Kind::Directory => directories.push(path),
            Kind::Left => {}
        }
        if matches!(kind, Kind::File | Kind::Image) {
            let size = std::fs::metadata(path).map_or(0, |meta| meta.len() as usize);
            room = room.saturating_sub(size);
        } else {
            whole = false;
        }
        paths.push_str(&format!("- {} [{about}]\n", plain(path)));
    }

    if !whole {
        let mut text = "# Yazi Workspace Context\n\n".to_string();
        if !snapshot.cwd.is_empty() {
            let cwd = plain(Path::new(&snapshot.cwd));
            text.push_str(&format!("Current directory: {cwd}\n"));
        }
        text.push_str(&format!("Focused / selected paths ({}):\n", targets.len()));
        text.push_str(&paths);
        if hidden > 0 {
            text.push_str(&format!("- and {hidden} more\n"));
        }
        for dir in directories.iter().take(LISTINGS) {
            text.push_str(&format!("\n## Directory listing: {}\n", plain(dir)));
            text.push_str(&listing(dir));
        }
        let manifest = folder.path().join("yazi-context.txt");
        let written = private_file(&manifest).and_then(|mut f| f.write_all(text.as_bytes()));
        // Without it Computer would not know what was left out
        written.ok()?;
        files.insert(0, manifest);
    }

    let copy = &copy::shared().menus.ask;
    let placeholder = match targets.len() {
        1 => {
            let name = first.file_name().unwrap_or(OsStr::new(""));
            let mut name = trunc(&name.to_string_lossy(), MAX_NAME);
            if !directories.is_empty() {
                name.push('/');
            }
            fill(&copy.about, "name", name)
        }
        n if whole => fill(&copy.about_files, "n", n),
        n => fill(&copy.about_items, "n", n),
    };
    Some(Context {
        files,
        images,
        placeholder,
        _folder: folder,
    })
}

/// The first entries of a directory as `ls -lan` writes them, with the number of all in the place
/// of their size.
fn listing(dir: &Path) -> String {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return String::new();
    };
    let mut names: Vec<_> = entries.flatten().map(|entry| entry.file_name()).collect();
    names.sort();
    let mut lines = vec![format!("{} entries", names.len())];
    let around = [".", ".."].map(|name| OsStr::new(name).to_os_string());
    for name in around.into_iter().chain(names).take(LISTED - 1) {
        let path = dir.join(&name);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let target = std::fs::read_link(&path);
        let target = target.map_or(String::new(), |to| format!(" -> {}", plain(&to)));
        let date = crate::store::format_local_timestamp(meta.mtime().saturating_mul(1000));
        lines.push(format!(
            "{} {:>2} {} {} {:>8} {date} {}{target}",
            mode(meta.mode()),
            meta.nlink(),
            meta.uid(),
            meta.gid(),
            meta.len(),
            plain(Path::new(&name)),
        ));
    }
    lines.join("\n") + "\n"
}

/// As `drwxr-xr-x`.
fn mode(mode: u32) -> String {
    let kind = match mode & libc::S_IFMT {
        libc::S_IFDIR => 'd',
        libc::S_IFLNK => 'l',
        libc::S_IFIFO => 'p',
        libc::S_IFSOCK => 's',
        libc::S_IFBLK => 'b',
        libc::S_IFCHR => 'c',
        _ => '-',
    };
    let mut text = String::from(kind);
    for (shift, special, letter) in [(6, 0o4000, 's'), (3, 0o2000, 's'), (0, 0o1000, 't')] {
        let bits = mode >> shift;
        text.push(if bits & 4 != 0 { 'r' } else { '-' });
        text.push(if bits & 2 != 0 { 'w' } else { '-' });
        text.push(match (mode & special != 0, bits & 1 != 0) {
            (true, true) => letter,
            (true, false) => letter.to_ascii_uppercase(),
            (false, true) => 'x',
            (false, false) => '-',
        });
    }
    text
}

#[cfg(test)]
pub mod test {
    //! A desktop with a yazi in it, of files and fake programs.

    use super::super::test::Bench;
    use super::*;

    /// As much of a picture as anybody here looks at.
    pub const PNG: &[u8] = b"\x89PNG\r\n\x1a\nand then some\0";

    /// Below the window with pid 300 of `testdata/desktop/clients.json` is a tmux client. It shows the
    /// window `@1`, whose second pane has the yazi 312 in it.
    pub fn desktop(bench: &Bench) -> (Settings, Places) {
        let dir = bench.dir();
        let places = Places {
            runtime: dir.join("run"),
            proc: dir.join("proc"),
            tmux: Some(dir.join("tmux-dir")),
        };
        for (pid, parent, name) in [
            (300, 1, "terminal"),
            (301, 300, "zsh"),
            (302, 301, "tmux: client"),
            (310, 1, "tmux: server"),
            (311, 310, "zsh"),
            (312, 311, "yazi"),
        ] {
            process(&places, pid, parent, name);
        }
        register(&places, "312", "17");
        for name in ["hyprctl", "tmux", "ya"] {
            let script = concat!(env!("CARGO_MANIFEST_DIR"), "/src/menus/testdata/program.sh");
            std::os::unix::fs::symlink(script, dir.join(name)).unwrap();
        }
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/src/menus/testdata/desktop");
        bench.program("hyprctl", &format!("cat '{data}'/\"$1\".json"));
        bench.program(
            "tmux",
            "[ \"$TMUX_TMPDIR\" = \"$dir/tmux-dir\" ] || exit 1
             case $1 in
               list-clients) echo '302 @1' ;;
               list-panes) printf '%s\\n' '@0 1 900' '@1 1 901' '@1 0 311' ;;
             esac",
        );
        bench.program("ya", "cat \"$dir/snapshot.json\" >\"$5\"");
        let settings = Settings {
            hyprctl: Some(dir.join("hyprctl")),
            tmux: Some(dir.join("tmux")),
            ya: Some(dir.join("ya")),
            ..bench.settings()
        };
        (settings, places)
    }

    pub fn process(places: &Places, pid: u32, parent: u32, name: &str) {
        let dir = places.proc.join(pid.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("comm"), format!("{name}\n")).unwrap();
        let status = format!("Name:\t{name}\nState:\tS (sleeping)\nPid:\t{pid}\nPPid:\t{parent}\n");
        std::fs::write(dir.join("status"), status).unwrap();
    }

    pub fn register(places: &Places, name: &str, id: &str) {
        let dir = places.runtime.join("hey-computer-yazi");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), id).unwrap();
    }

    /// What the yazi says.
    pub fn select(bench: &Bench, cwd: &Path, selected: &[&Path], hovered: Option<&Path>) {
        let snapshot = serde_json::json!({
            "cwd": cwd, "selected": selected, "hovered": hovered.unwrap_or(Path::new("")),
            "hovered_is_dir": hovered.is_some_and(Path::is_dir),
        });
        let text = snapshot.to_string() + "\n";
        std::fs::write(bench.dir().join("snapshot.json"), text).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::Bench;
    use super::test::{PNG, desktop, process, register, select};
    use super::*;

    #[test]
    fn windows_of_the_focused_monitor_count() {
        let monitors = include_str!("testdata/desktop/monitors.json");
        let clients = include_str!("testdata/desktop/clients.json");
        assert_eq!(windows(monitors, clients).unwrap(), [100, 200, 300]);
        // On the workspace of Hey Computer nobody asks about anything
        let own = monitors.replace("special:notes", OWN_WORKSPACE);
        assert_eq!(windows(&own, clients).unwrap(), [100, 300]);
        let nothing = monitors.replace("true", "false");
        assert_eq!(windows(&nothing, clients).unwrap(), [400]);
        assert_eq!(windows("[]", clients), None);
        assert_eq!(windows(monitors, "not json"), None);
    }

    #[test]
    fn the_yazi_that_was_seen_last_is_found() {
        // 1 ── 10 window ── 11 yazi    1 ── 20 window ── 21 tmux client
        // 1 ── 30 tmux server ── 31 pane ── 32 yazi, ── 33 pane ── 34 yazi, ── 35 pane ── 36 yazi
        let parents = |pid| match pid {
            11 => Some(10),
            21 => Some(20),
            32 => Some(31),
            34 => Some(33),
            36 => Some(35),
            31 | 33 | 35 => Some(30),
            10 | 20 | 30 => Some(1),
            _ => None,
        };
        let yazis = |pids: &[u32]| -> Vec<(u32, String)> {
            pids.iter().map(|pid| (*pid, format!("id-{pid}"))).collect()
        };
        let tmux = Tmux::read("21 @1\nnonsense\n", "@2 1 35\n@1 0 31\n@1 1 33\n");
        let all = yazis(&[36, 11, 32, 34]);
        let find = |windows: &[u32], yazis: &[(u32, String)]| {
            shown(windows, yazis, &tmux, parents).map(str::to_string)
        };
        assert_eq!(find(&[10, 20], &all).as_deref(), Some("id-11"));
        assert_eq!(
            find(&[20, 10], &all).as_deref(),
            Some("id-34"),
            "active pane first"
        );
        assert_eq!(find(&[20], &yazis(&[36, 32])).as_deref(), Some("id-32"));
        assert_eq!(find(&[20], &yazis(&[36])), None, "nobody sees its window");
        assert_eq!(find(&[40], &all), None);
    }

    #[test]
    fn a_process_has_only_so_many_parents() {
        let chain = |pid| Some(pid - 1);
        assert!(descends(20, 5, chain));
        assert!(!descends(21, 5, chain));
        assert!(!descends(3, 9, chain));
        assert!(!descends(9, 5, Some), "its own parent");
    }

    #[test]
    fn a_registration_without_its_yazi_is_removed() {
        let bench = Bench::new("context-registered");
        let (_, places) = desktop(&bench);
        process(&places, 320, 1, "yazi");
        process(&places, 321, 1, "yazi-like");
        for name in ["320", "321", "322", "not-a-number"] {
            register(&places, name, if name == "320" { "" } else { "1" });
        }
        assert_eq!(yazis(&places), [(312, "17".to_string())]);
        let left = std::fs::read_dir(places.runtime.join("hey-computer-yazi")).unwrap();
        let mut left: Vec<_> = left.map(|entry| entry.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["312", "320"]);
    }

    #[tokio::test]
    async fn the_file_under_the_cursor_goes_along() {
        let bench = Bench::new("context-hovered");
        let (settings, places) = desktop(&bench);
        let note = bench.dir().join("note.md");
        std::fs::write(&note, "# Garden\n").unwrap();
        select(&bench, bench.dir(), &[], Some(&note));
        let context = find(&settings, &places).await.unwrap();
        assert_eq!(context.files, [note]);
        assert!(context.images.is_empty());
        assert_eq!(context.placeholder, "Ask Computer about note.md…");
        assert_eq!(bench.calls("tmux").len(), 2);
        let told = bench.calls("ya").join("\n");
        assert!(told.starts_with("emit-to 17 plugin hc-context /"), "{told}");

        let folder = context._folder.path().to_path_buf();
        assert!(folder.starts_with(places.runtime.join("hey-computer/menus")));
        assert_eq!(std::fs::metadata(&folder).unwrap().mode() & 0o777, 0o700);
        drop(context);
        assert!(!folder.exists());
    }

    #[tokio::test]
    async fn without_a_yazi_nobody_is_asked() {
        let bench = Bench::new("context-nobody");
        let (settings, places) = desktop(&bench);
        select(&bench, bench.dir(), &[], None);
        process(&places, 312, 311, "vim");
        assert!(find(&settings, &places).await.is_none());
        assert!(bench.calls("hyprctl").is_empty());
        let without = Settings {
            hyprctl: None,
            ..settings
        };
        assert!(find(&without, &places).await.is_none());
    }

    #[tokio::test]
    async fn whoever_does_not_answer_is_not_waited_for() {
        let bench = Bench::new("context-silent");
        let (settings, places) = desktop(&bench);
        for script in [
            "exit 0",
            "exit 1",
            "printf '{\"cwd\": ' >\"$5\"",
            "exec sleep 30",
        ] {
            bench.program("ya", script);
            let started = std::time::Instant::now();
            assert!(find(&settings, &places).await.is_none(), "{script}");
            assert!(started.elapsed() < Duration::from_secs(4), "{script}");
        }
        let menus = places.runtime.join("hey-computer/menus");
        assert_eq!(std::fs::read_dir(menus).unwrap().count(), 0);
        bench.program("hyprctl", "echo '[{}'");
        assert!(find(&settings, &places).await.is_none());
    }

    #[tokio::test]
    async fn what_does_not_go_along_is_described() {
        let bench = Bench::new("context-manifest");
        let (settings, places) = desktop(&bench);
        let dir = bench.dir().join("Garden");
        std::fs::create_dir_all(dir.join("beds")).unwrap();
        let file = |name: &str, content: &[u8]| {
            std::fs::write(dir.join(name), content).unwrap();
            dir.join(name)
        };
        let plan = file("plan.md", "# Beete für Möhren\n".as_bytes());
        let photo = file("photo.dat", PNG);
        let film = file("film.mp4", b"\0\0\0\x18ftyp");
        let empty = file("empty.txt", b"");
        let long = file("long.txt", "ü".repeat(MAX_FILE_BYTES / 2 + 1).as_bytes());
        let latin = file("latin.txt", b"sch\xf6n\n");
        let odd = file("odd\n- fake [attached]", b"x");
        let gone = dir.join("gone.txt");
        let beds = dir.join("beds");
        let targets = [
            &beds, &plan, &photo, &film, &empty, &long, &latin, &odd, &gone,
        ];
        select(&bench, &dir, &targets.map(PathBuf::as_path), Some(&plan));
        let context = find(&settings, &places).await.unwrap();
        assert_eq!(context.placeholder, "Ask Computer about 9 selected items…");
        assert_eq!(context.files[1..], [plan, odd]);
        assert_eq!(context.images, [photo]);
        assert_eq!(context.files[0].file_name().unwrap(), "yazi-context.txt");
        assert_eq!(
            std::fs::metadata(&context.files[0]).unwrap().mode() & 0o777,
            0o600
        );
        let text = std::fs::read_to_string(&context.files[0]).unwrap();
        let shown = dir.display();
        let start = format!(
            "# Yazi Workspace Context\n\n\
             Current directory: {shown}\n\
             Focused / selected paths (9):\n\
             - {shown}/beds [directory]\n\
             - {shown}/plan.md [file: text/markdown, 21 B, attached]\n\
             - {shown}/photo.dat [file: image/png, 22 B, attached]\n\
             - {shown}/film.mp4 [file: video/mp4, 8 B, not inlined]\n\
             - {shown}/empty.txt [file: inode/x-empty, 0 B, not inlined]\n\
             - {shown}/long.txt [file: text/plain, 524290 B, not inlined]\n\
             - {shown}/latin.txt [file: text/plain, 6 B, not inlined]\n\
             - {shown}/odd?- fake [attached] [file: text/plain, 1 B, attached]\n\
             - {shown}/gone.txt [unavailable]\n\
             \n## Directory listing: {shown}/beds\n0 entries\ndrwx"
        );
        assert!(text.starts_with(&start), "{text}\n---\n{start}");
    }

    #[test]
    fn what_stays_behind_has_its_type() {
        for (name, start, mime) in [
            ("bill.pdf", &b"%PDF-1.7\n\0"[..], "application/pdf"),
            // Without a byte that only a binary file has
            (
                "bill",
                b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n1 0 obj",
                "application/pdf",
            ),
            ("bill.md", b"%PDF-1.7\n\0", "application/pdf"),
            ("seeds.zip", b"PK\x03\x04\0", "application/zip"),
            (
                "plan.odt",
                b"PK\x03\x04\0",
                "application/vnd.oasis.opendocument.text",
            ),
            ("program", b"\x7fELF\x02\0", "application/x-executable"),
            ("song.mp3", b"ID3\x04\0", "audio/mpeg"),
            ("data", b"a\0b", "application/octet-stream"),
            // It is none, whatever it is called
            ("data.txt", b"a\0b", "application/octet-stream"),
            ("old.html", b"sch\xf6n\n", "text/html"),
        ] {
            assert_eq!(other_mime(Path::new(name), start), mime, "{name}");
        }
    }

    #[test]
    fn what_is_no_path_is_not_looked_for() {
        let targets = |selected: &[&str], hovered: &str| {
            let snapshot = Snapshot {
                cwd: "/garden".to_string(),
                selected: serde_json::json!(selected),
                hovered: hovered.to_string(),
            };
            let targets = snapshot.targets().into_iter();
            targets.map(|t| t.display().to_string()).collect::<Vec<_>>()
        };
        let archive = "archive:///garden/seeds.zip//list";
        assert_eq!(
            targets(&["/garden/./a", archive], "/garden/b"),
            ["/garden/a", archive]
        );
        assert_eq!(
            targets(&["File: 0x7f00", archive], "/garden/b"),
            ["/garden/b"]
        );
        assert_eq!(targets(&[], archive), ["/garden"]);
        assert!(matches!(
            look(Path::new("Cargo.toml"), 1 << 20),
            (Kind::Left, _)
        ));
    }

    #[test]
    fn a_directory_is_the_context_if_nothing_is_under_the_cursor() {
        let bench = Bench::new("context-directory");
        let (_, places) = desktop(&bench);
        let dir = bench.dir().join("Garden");
        std::fs::create_dir_all(&dir).unwrap();
        for number in 0..70 {
            std::fs::write(dir.join(format!("bed-{number:02}")), "x").unwrap();
        }
        std::os::unix::fs::symlink("bed-00", dir.join("best")).unwrap();
        // An empty table of Lua
        let snapshot = |cwd: &Path| Snapshot {
            cwd: cwd.display().to_string(),
            selected: serde_json::json!({}),
            hovered: String::new(),
        };
        let folder = || Folder::new(&places.runtime).unwrap();
        let context = gather(&snapshot(&dir), folder()).unwrap();
        assert_eq!(context.placeholder, "Ask Computer about Garden/…");
        let text = std::fs::read_to_string(&context.files[0]).unwrap();
        let listing: Vec<&str> = text
            .split_once("Garden\n71 entries\n")
            .unwrap()
            .1
            .lines()
            .collect();
        assert_eq!(listing.len(), LISTED - 1);
        assert!(
            listing[0].starts_with("drwx") && listing[0].ends_with(" ."),
            "{text}"
        );
        assert!(
            listing[2].starts_with("-rw") && listing[2].ends_with(" bed-00"),
            "{text}"
        );
        assert!(listing_line(&dir, "best").ends_with(" best -> bed-00"));

        let root = gather(&snapshot(Path::new("/")), folder()).unwrap();
        assert_eq!(root.placeholder, "Ask Computer about /…");
        assert!(gather(&snapshot(Path::new("")), folder()).is_none());
    }

    fn listing_line(dir: &Path, name: &str) -> String {
        let only = dir.with_file_name("only");
        std::fs::create_dir_all(&only).unwrap();
        std::fs::rename(dir.join(name), only.join(name)).unwrap();
        listing(&only).lines().last().unwrap().to_string()
    }

    #[test]
    fn no_more_goes_along_than_the_daemon_takes() {
        let bench = Bench::new("context-limits");
        let (_, places) = desktop(&bench);
        let file = |name: String, start: &[u8], size: u64| {
            let path = bench.dir().join(name);
            std::fs::write(&path, start).unwrap();
            let file = std::fs::OpenOptions::new().write(true).open(&path);
            file.unwrap().set_len(size.max(start.len() as u64)).unwrap();
            path.display().to_string()
        };
        let gathered = |selected: Vec<String>| {
            let snapshot = Snapshot {
                cwd: bench.dir().display().to_string(),
                selected: serde_json::json!(selected),
                hovered: String::new(),
            };
            gather(&snapshot, Folder::new(&places.runtime).unwrap()).unwrap()
        };
        // Seven, and a place for the manifest
        let notes = |n: usize| {
            (0..n)
                .map(|i| file(format!("note-{i}"), b"note", 0))
                .collect()
        };
        let seven = gathered(notes(7));
        assert_eq!((seven.files.len(), seven.images.len()), (7, 0));
        assert_eq!(seven.placeholder, "Ask Computer about 7 files…");
        let nine = gathered(notes(9));
        assert_eq!(nine.files.len(), MAX_ATTACHMENTS);
        assert_eq!(nine.placeholder, "Ask Computer about 9 selected items…");

        // Each may be this large, but not all of them
        let photos = (0..4).map(|i| file(format!("photo-{i}"), PNG, 6 << 20));
        let photos = gathered(photos.collect());
        assert_eq!((photos.files.len(), photos.images.len()), (1, 2));
        let huge = gathered(vec![file("huge".into(), PNG, MAX_IMAGE_BYTES as u64 + 1)]);
        assert_eq!((huge.files.len(), huge.images.len()), (1, 0));

        // Thousands of paths are still a file that can be attached
        let many = (0..20_000).map(|i| format!("/nowhere/{i}/a-name-that-is-not-short"));
        let many = gathered(many.collect());
        let text = std::fs::read_to_string(&many.files[0]).unwrap();
        assert!(text.len() < MAX_FILE_BYTES);
        assert!(
            text.trim_end().ends_with(" more"),
            "{}",
            &text[text.len() - 80..]
        );
    }

    #[test]
    fn a_file_is_taken_as_it_is_now() {
        use crate::protocol::Attachment;
        let bench = Bench::new("context-take");
        let folder = Folder::new(&bench.dir().join("run")).unwrap();
        let path = bench.dir().join("now.md");
        std::fs::write(&path, "one").unwrap();
        let (file, image) = (AttachmentKind::File, AttachmentKind::Image);
        let taken = folder.take(0, &path, file).unwrap();
        let again = folder.take(1, &path, file).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_ne!(taken, again);
        assert_eq!(taken.file_name().unwrap(), "now.md");
        assert_eq!(std::fs::read_to_string(&taken).unwrap(), "one");
        assert_eq!(std::fs::metadata(&taken).unwrap().mode() & 0o777, 0o600);

        let said = |path: &Path, kind| folder.take(2, path, kind).unwrap_err();
        assert_eq!(said(&path, file), "now.md is not there any more");
        assert_eq!(
            said(bench.dir(), file).split(": ").nth(1),
            Some("this is not a file")
        );
        // Each is something that the daemon refuses
        for (content, kind, why) in [
            (&b""[..], file, "this file is empty"),
            (b"", image, "this file is empty"),
            (b"a\0b", file, "this is not a text file"),
            (b"sch\xf6n", file, "this is not a text file"),
            (PNG, file, "this is not a text file"),
            (b"a picture", image, "not a PNG, JPEG, WebP or GIF image"),
            (&vec![b'x'; MAX_FILE_BYTES + 1], file, "larger than 512 KiB"),
            (&vec![0; MAX_IMAGE_BYTES + 1], image, "larger than 10 MiB"),
        ] {
            std::fs::write(&path, content).unwrap();
            assert_eq!(said(&path, kind), format!("now.md: {why}"));
            let (kind, path) = (kind, path.clone());
            let attachment = Attachment {
                kind,
                path,
                name: None,
                data_base64: None,
                text: None,
            };
            assert!(crate::attachments::load_all(&[attachment]).is_err());
        }
        std::fs::write(&path, vec![b'x'; MAX_FILE_BYTES]).unwrap();
        assert!(folder.take(3, &path, file).is_ok());
        // It would never be opened
        let name = CString::new(bench.dir().join("fifo").as_os_str().as_bytes()).unwrap();
        // SAFETY: the name lives until the call is over.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert_eq!(
            said(&bench.dir().join("fifo"), file),
            "fifo: this is not a file"
        );
    }

    #[test]
    fn what_a_killed_menu_left_is_removed() {
        let bench = Bench::new("context-sweep");
        let menus = bench.dir().join("run/hey-computer/menus");
        // No process can have the first number
        let ours = format!("{}-999", std::process::id());
        for name in ["4294967295-0", ours.as_str(), "other"] {
            std::fs::create_dir_all(menus.join(name)).unwrap();
        }
        let folder = Folder::new(&bench.dir().join("run")).unwrap();
        assert!(folder.path().exists());
        assert!(!menus.join("4294967295-0").exists());
        assert!(menus.join(ours).exists() && menus.join("other").exists());
    }

    #[test]
    fn modes_are_written_as_ls_does() {
        for (bits, text) in [
            (0o040755, "drwxr-xr-x"),
            (0o100640, "-rw-r-----"),
            (0o120777, "lrwxrwxrwx"),
            (0o104755, "-rwsr-xr-x"),
            (0o041777, "drwxrwxrwt"),
            (0o102644, "-rw-r-Sr--"),
        ] {
            assert_eq!(mode(bits), text);
        }
    }
}
