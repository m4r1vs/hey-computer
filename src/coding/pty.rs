//! Async Unix PTY helper built strictly on `libc` (`openpty`, `TIOCSWINSZ`,
//! `setsid`, `TIOCSCTTY`, `PR_SET_NO_NEW_PRIVS`) and `tokio::io::unix::AsyncFd`.
//!
//! Zero extra crates and zero PTY-byte logging (`SEC-10`).

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::io::unix::AsyncFd;
use tokio::sync::watch;

/// Minimum and maximum clamped terminal columns for `TIOCSWINSZ`.
pub const MIN_PTY_COLS: u16 = 1;
pub const MAX_PTY_COLS: u16 = 500;
/// Minimum and maximum clamped terminal rows for `TIOCSWINSZ`.
pub const MIN_PTY_ROWS: u16 = 1;
pub const MAX_PTY_ROWS: u16 = 200;

const SIGKILL_GRACE: Duration = Duration::from_millis(400);

/// Clamp terminal dimensions to safe `winsize` bounds (`cols: 1..=500`, `rows: 1..=200`).
pub fn clamp_pty_size(cols: u16, rows: u16) -> (u16, u16) {
    (
        cols.clamp(MIN_PTY_COLS, MAX_PTY_COLS),
        rows.clamp(MIN_PTY_ROWS, MAX_PTY_ROWS),
    )
}

fn clamped_winsize(cols: u16, rows: u16) -> libc::winsize {
    let (c, r) = clamp_pty_size(cols, rows);
    libc::winsize {
        ws_row: r,
        ws_col: c,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

fn set_cloexec(fd: libc::c_int) -> Result<()> {
    // SAFETY: `fd` is a valid open file descriptor owned by this process.
    let fd_flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if fd_flags < 0 {
        return Err(io::Error::last_os_error()).context("fcntl(F_GETFD) on PTY fd");
    }
    // SAFETY: `fd` is valid and `FD_CLOEXEC` is a valid descriptor flag.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, fd_flags | libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error()).context("fcntl(F_SETFD, FD_CLOEXEC) on PTY fd");
    }
    Ok(())
}

fn set_nonblock_and_cloexec(fd: libc::c_int) -> Result<()> {
    // SAFETY: `fd` is a valid open file descriptor owned by this process.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error()).context("fcntl(F_GETFL) on PTY master");
    }
    // SAFETY: `fd` is valid and `flags | O_NONBLOCK` is a valid status flag mask.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error()).context("fcntl(F_SETFL, O_NONBLOCK) on PTY master");
    }
    set_cloexec(fd)
}

fn apply_winsize(fd: libc::c_int, cols: u16, rows: u16) -> Result<()> {
    let ws = clamped_winsize(cols, rows);
    // SAFETY: `fd` is a valid PTY master descriptor and `&ws` points to a valid `libc::winsize`.
    let rc = unsafe { libc::ioctl(fd, libc::TIOCSWINSZ as _, &ws) };
    if rc < 0 {
        return Err(io::Error::last_os_error()).context("ioctl(TIOCSWINSZ) failed");
    }
    Ok(())
}

struct PtyProcess {
    pid: libc::pid_t,
    /// True when this process directly owns/spawned `pid` in its own process group.
    /// False for master FDs adopted over `SCM_RIGHTS` from `hc-sandbox-runner`.
    local_child: bool,
    exited: Arc<AtomicBool>,
    /// Shared PID-reuse guard: held across `kill(-pid, ...)` and `child.wait()` so a
    /// signal can NEVER be sent to `pid` after it has been reaped.
    reaped: Arc<Mutex<bool>>,
    terminated: AtomicBool,
    /// Explicit callback invoked on `terminate()` / `Drop` for runner-adopted PTYs so
    /// revocation (`4403`) or session stop terminates the runner child immediately.
    remote_terminate: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Optional RAII keepalive / cleanup guards dropped only when all PTY handles drop.
    cleanup_guards: Mutex<Vec<Box<dyn Send + Sync>>>,
}

impl PtyProcess {
    fn signal_pgrp(&self, sig: libc::c_int) {
        if !self.local_child || self.pid <= 1 {
            return;
        }
        let Ok(reaped) = self.reaped.lock() else {
            return;
        };
        if *reaped {
            return;
        }
        // SAFETY: `getpgrp()` is always safe and cannot fail.
        let my_pgrp = unsafe { libc::getpgrp() };
        if self.pid != my_pgrp {
            // SAFETY: `self.pid > 1`, differs from our own process group, and `reaped` is held
            // while false so the PID cannot have been reaped or reused.
            unsafe {
                let _ = libc::kill(-self.pid, sig);
            }
        }
    }

    fn invoke_remote_terminate(&self) {
        if let Ok(mut cb) = self.remote_terminate.lock()
            && let Some(f) = cb.take()
        {
            f();
        }
    }

    fn terminate_sync(&self) {
        if !self.local_child {
            self.invoke_remote_terminate();
            return;
        }
        if self.exited.load(Ordering::SeqCst) {
            return;
        }
        if self.terminated.swap(true, Ordering::SeqCst) {
            return;
        }
        self.signal_pgrp(libc::SIGHUP);
        self.signal_pgrp(libc::SIGTERM);
    }

    fn push_cleanup_guard(&self, guard: Box<dyn Send + Sync>) {
        if let Ok(mut guards) = self.cleanup_guards.lock() {
            guards.push(guard);
        }
    }
}

impl Drop for PtyProcess {
    fn drop(&mut self) {
        if !self.local_child {
            self.invoke_remote_terminate();
            return;
        }
        if self.exited.load(Ordering::SeqCst) {
            return;
        }
        self.terminate_sync();
        if self.pid > 1
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            let pid = self.pid;
            let exited = Arc::clone(&self.exited);
            let reaped = Arc::clone(&self.reaped);
            handle.spawn(async move {
                tokio::time::sleep(SIGKILL_GRACE).await;
                if !exited.load(Ordering::SeqCst)
                    && let Ok(reaped_guard) = reaped.lock()
                    && !*reaped_guard
                {
                    // SAFETY: `getpgrp()` is safe; `pid > 1` and checked != `my_pgrp`.
                    let my_pgrp = unsafe { libc::getpgrp() };
                    if pid != my_pgrp {
                        // SAFETY: Escalate to SIGKILL only if child ignored SIGHUP+SIGTERM,
                        // while holding `reaped_guard` so PID cannot be reused.
                        unsafe {
                            let _ = libc::kill(-pid, libc::SIGKILL);
                        }
                    }
                }
            });
        }
    }
}

/// Async read half of an open PTY master descriptor.
pub struct PtyReader {
    master: Arc<AsyncFd<OwnedFd>>,
    _process: Arc<PtyProcess>,
}

impl PtyReader {
    /// Read available bytes from the PTY master.
    ///
    /// Maps Linux's slave-closed `EIO` error cleanly to `Ok(0)` (EOF).
    pub async fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            let mut guard = self.master.readable().await?;
            match guard.try_io(|inner| {
                let fd = inner.get_ref().as_raw_fd();
                loop {
                    // SAFETY: `fd` is owned by `inner` for the duration of the call, and `buf`
                    // provides `buf.len()` writable bytes.
                    let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
                    if n >= 0 {
                        return Ok(n as usize);
                    }
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    // On Linux, reading the PTY master after the slave closes yields EIO.
                    if err.raw_os_error() == Some(libc::EIO) {
                        return Ok(0);
                    }
                    return Err(err);
                }
            }) {
                Ok(result) => return result,
                Err(_would_block) => continue,
            }
        }
    }
}

/// Async write half of an open PTY master descriptor.
pub struct PtyWriter {
    master: Arc<AsyncFd<OwnedFd>>,
    _process: Arc<PtyProcess>,
}

impl PtyWriter {
    /// Write a slice of bytes to the PTY master, returning the number of bytes written.
    pub async fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.is_empty() {
            return Ok(0);
        }
        loop {
            let mut guard = self.master.writable().await?;
            match guard.try_io(|inner| {
                let fd = inner.get_ref().as_raw_fd();
                loop {
                    // SAFETY: `fd` is owned by `inner` and `data` is readable for `data.len()`.
                    let n = unsafe { libc::write(fd, data.as_ptr().cast(), data.len()) };
                    if n >= 0 {
                        return Ok(n as usize);
                    }
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(err);
                }
            }) {
                Ok(result) => return result,
                Err(_would_block) => continue,
            }
        }
    }

    /// Write all bytes in `data` to the PTY master.
    pub async fn write_all(&mut self, mut data: &[u8]) -> io::Result<()> {
        while !data.is_empty() {
            let n = self.write(data).await?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "failed to write to PTY master",
                ));
            }
            data = &data[n..];
        }
        Ok(())
    }
}

/// Control handle for resizing, terminating, and awaiting exit of a split PTY session.
pub struct PtyControl {
    master: Arc<AsyncFd<OwnedFd>>,
    process: Arc<PtyProcess>,
    exit_rx: watch::Receiver<Option<i32>>,
    cancel_rx: Option<watch::Receiver<bool>>,
}

impl PtyControl {
    /// Resize the PTY via `TIOCSWINSZ` (clamping `cols` to `1..=500`, `rows` to `1..=200`).
    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        apply_winsize(self.master.get_ref().as_raw_fd(), cols, rows)
    }

    /// Child process ID (or remote runner child PID).
    pub fn pid(&self) -> u32 {
        self.process.pid.max(0) as u32
    }

    /// Return the exit code immediately if the child has already exited.
    pub fn try_exit_code(&self) -> Option<i32> {
        *self.exit_rx.borrow()
    }

    /// Wait until the child exits and return its exit code.
    pub async fn wait_exit(&mut self) -> i32 {
        loop {
            if let Some(code) = *self.exit_rx.borrow() {
                return code;
            }
            if self.exit_rx.changed().await.is_err() {
                return self.exit_rx.borrow().unwrap_or(-1);
            }
        }
    }

    /// Wait until an external cancellation signal (e.g. `CodingStop` or daemon shutdown)
    /// fires for this PTY attachment. Pends forever if no cancellation channel is attached.
    pub async fn cancelled(&mut self) {
        let Some(ref mut rx) = self.cancel_rx else {
            std::future::pending::<()>().await;
            return;
        };
        loop {
            if *rx.borrow() {
                return;
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    }

    /// Gracefully terminate the child process group (`SIGHUP` -> `SIGTERM`, escalating to
    /// `SIGKILL` after a short grace period if needed) and wait for reaping.
    ///
    /// For runner-adopted PTYs, immediately invokes the remote terminate callback so
    /// `hc-sandbox-runner` kills the sandbox child promptly (e.g. on mTLS `4403` revocation).
    pub async fn terminate(&mut self) {
        self.process.terminate_sync();
        if !self.process.local_child {
            let _ = tokio::time::timeout(Duration::from_secs(2), self.wait_exit()).await;
            return;
        }
        if tokio::time::timeout(SIGKILL_GRACE, self.wait_exit())
            .await
            .is_err()
        {
            self.process.signal_pgrp(libc::SIGKILL);
            let _ = tokio::time::timeout(Duration::from_secs(2), self.wait_exit()).await;
        }
    }
}

/// Live PTY session wrapping an async non-blocking master FD and its child process.
pub struct PtySession {
    master: Arc<AsyncFd<OwnedFd>>,
    process: Arc<PtyProcess>,
    exit_rx: watch::Receiver<Option<i32>>,
    cancel_rx: Option<watch::Receiver<bool>>,
}

impl PtySession {
    /// Attach an external cancellation receiver and/or RAII cleanup guard tied to this
    /// PTY session's full lifetime (across `split()` handles).
    pub fn with_cancel_and_guard(
        mut self,
        cancel_rx: Option<watch::Receiver<bool>>,
        guard: Option<Box<dyn Send + Sync>>,
    ) -> Self {
        if let Some(rx) = cancel_rx {
            self.cancel_rx = Some(rx);
        }
        if let Some(g) = guard {
            self.process.push_cleanup_guard(g);
        }
        self
    }

    /// Split into independent async reader, writer, and control handles.
    pub fn split(self) -> (PtyReader, PtyWriter, PtyControl) {
        let reader = PtyReader {
            master: Arc::clone(&self.master),
            _process: Arc::clone(&self.process),
        };
        let writer = PtyWriter {
            master: Arc::clone(&self.master),
            _process: Arc::clone(&self.process),
        };
        let control = PtyControl {
            master: self.master,
            process: self.process,
            exit_rx: self.exit_rx,
            cancel_rx: self.cancel_rx,
        };
        (reader, writer, control)
    }

    /// Wrap an existing PTY master FD adopted from `hc-sandbox-runner` via `SCM_RIGHTS`.
    pub fn from_adopted_master_fd(
        master: OwnedFd,
        pid: i32,
        exit_rx: watch::Receiver<Option<i32>>,
        on_terminate: Option<Box<dyn FnOnce() + Send>>,
        guard: Option<Box<dyn Send + Sync>>,
    ) -> Result<Self> {
        set_nonblock_and_cloexec(master.as_raw_fd())?;
        // SAFETY: `master` is a valid, non-blocking `OwnedFd` owned exclusively by `AsyncFd`
        // so the descriptor cannot be closed out from under the Tokio epoll reactor.
        let async_master = unsafe { AsyncFd::register(master) }
            .context("registering adopted PTY master fd with Tokio reactor")?;
        let exited = Arc::new(AtomicBool::new(exit_rx.borrow().is_some()));
        let guards = guard.into_iter().collect();
        let process = Arc::new(PtyProcess {
            pid,
            local_child: false,
            exited,
            reaped: Arc::new(Mutex::new(true)),
            terminated: AtomicBool::new(false),
            remote_terminate: Mutex::new(on_terminate),
            cleanup_guards: Mutex::new(guards),
        });
        Ok(Self {
            master: Arc::new(async_master),
            process,
            exit_rx,
            cancel_rx: None,
        })
    }

    /// Resize the PTY via `TIOCSWINSZ` (clamping `cols` to `1..=500`, `rows` to `1..=200`).
    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        apply_winsize(self.master.get_ref().as_raw_fd(), cols, rows)
    }

    /// Child process ID.
    pub fn pid(&self) -> u32 {
        self.process.pid.max(0) as u32
    }

    /// Raw file descriptor of the PTY master (used for `SCM_RIGHTS` handoff by
    /// `hc-sandbox-runner`).
    pub fn master_raw_fd(&self) -> libc::c_int {
        self.master.get_ref().as_raw_fd()
    }

    /// Return the exit code immediately if the child has already exited.
    pub fn try_exit_code(&self) -> Option<i32> {
        *self.exit_rx.borrow()
    }

    /// Wait until the child exits and return its exit code.
    pub async fn wait_exit(&mut self) -> i32 {
        loop {
            if let Some(code) = *self.exit_rx.borrow() {
                return code;
            }
            if self.exit_rx.changed().await.is_err() {
                return self.exit_rx.borrow().unwrap_or(-1);
            }
        }
    }

    /// Read bytes directly from the PTY master.
    pub async fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut reader = PtyReader {
            master: Arc::clone(&self.master),
            _process: Arc::clone(&self.process),
        };
        reader.read(buf).await
    }

    /// Write all bytes directly to the PTY master.
    pub async fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        let mut writer = PtyWriter {
            master: Arc::clone(&self.master),
            _process: Arc::clone(&self.process),
        };
        writer.write_all(data).await
    }

    /// Gracefully terminate the child process group (`SIGHUP` -> `SIGTERM`, then `SIGKILL` if
    /// needed) and wait for reaping.
    pub async fn terminate(&mut self) {
        self.process.terminate_sync();
        if !self.process.local_child {
            let _ = tokio::time::timeout(Duration::from_secs(2), self.wait_exit()).await;
            return;
        }
        if tokio::time::timeout(SIGKILL_GRACE, self.wait_exit())
            .await
            .is_err()
        {
            self.process.signal_pgrp(libc::SIGKILL);
            let _ = tokio::time::timeout(Duration::from_secs(2), self.wait_exit()).await;
        }
    }
}

/// Spawn `cmd` attached to a fresh local PTY with initial size `(cols, rows)`.
///
/// The child starts in its own session (`setsid`), acquires the slave PTY as its
/// controlling terminal (`TIOCSCTTY`), redirects stdin/stdout/stderr to the slave,
/// closes extra PTY descriptors, and sets `PR_SET_NO_NEW_PRIVS` on Linux.
pub fn open_local_pty(cmd: &mut Command, cols: u16, rows: u16) -> Result<PtySession> {
    let mut master_raw: libc::c_int = -1;
    let mut slave_raw: libc::c_int = -1;
    #[cfg(target_os = "linux")]
    let ws = clamped_winsize(cols, rows);
    #[cfg(not(target_os = "linux"))]
    let mut ws = clamped_winsize(cols, rows);
    // SAFETY: `openpty` writes two newly created valid FDs into `master_raw` and `slave_raw`
    // when it returns 0, using `ws` as the initial window size.
    let rc = unsafe {
        #[cfg(target_os = "linux")]
        let winp: *const libc::winsize = &ws;
        #[cfg(not(target_os = "linux"))]
        let winp: *mut libc::winsize = &mut ws;
        libc::openpty(
            &mut master_raw,
            &mut slave_raw,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            winp,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error()).context("openpty failed");
    }

    // SAFETY: `openpty` returned 0, so both descriptors are fresh and owned exclusively by us.
    let master_fd = unsafe { OwnedFd::from_raw_fd(master_raw) };
    // SAFETY: Same as above.
    let slave_fd = unsafe { OwnedFd::from_raw_fd(slave_raw) };

    set_nonblock_and_cloexec(master_fd.as_raw_fd())?;
    // Set FD_CLOEXEC on slave_fd immediately so concurrent subprocess spawns in other threads
    // never inherit it; `dup2` onto 0/1/2 inside `pre_exec` clears FD_CLOEXEC in the child.
    set_cloexec(slave_fd.as_raw_fd())?;
    apply_winsize(master_fd.as_raw_fd(), cols, rows)?;

    let master_fd_num = master_fd.as_raw_fd();
    let slave_fd_num = slave_fd.as_raw_fd();

    // SAFETY: The `pre_exec` closure runs in the forked child before `exec` and invokes only
    // async-signal-safe syscalls (`setsid`, `ioctl`, `dup2`, `fcntl`, `close`, `prctl`).
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::ioctl(slave_fd_num, libc::TIOCSCTTY as _, 0 as libc::c_int) < 0 {
                return Err(io::Error::last_os_error());
            }
            for target in [0, 1, 2] {
                if slave_fd_num != target {
                    if libc::dup2(slave_fd_num, target) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                } else {
                    let fd_flags = libc::fcntl(target, libc::F_GETFD);
                    if fd_flags >= 0 && (fd_flags & libc::FD_CLOEXEC) != 0 {
                        let _ = libc::fcntl(target, libc::F_SETFD, fd_flags & !libc::FD_CLOEXEC);
                    }
                }
            }
            if master_fd_num > 2 {
                let _ = libc::close(master_fd_num);
            }
            if slave_fd_num > 2 {
                let _ = libc::close(slave_fd_num);
            }
            #[cfg(target_os = "linux")]
            {
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }

    let mut child = cmd.spawn().context("spawning child attached to PTY")?;
    // Close our copy of the slave FD immediately so the master receives EOF/EIO when the child exits.
    drop(slave_fd);

    let pid = child.id() as libc::pid_t;
    // SAFETY: `master_fd` is a valid, non-blocking `OwnedFd` owned exclusively by `AsyncFd`
    // so the descriptor cannot be closed out from under the Tokio epoll reactor.
    let async_master = unsafe { AsyncFd::register(master_fd) }
        .context("registering PTY master fd with Tokio reactor")?;

    let (exit_tx, exit_rx) = watch::channel::<Option<i32>>(None);
    let exited = Arc::new(AtomicBool::new(false));
    let exited_reaper = Arc::clone(&exited);
    let reaped = Arc::new(Mutex::new(false));
    let reaped_reaper = Arc::clone(&reaped);
    tokio::task::spawn_blocking(move || {
        // Wait for child exit WITHOUT reaping first (`WNOWAIT`) so the PID remains reserved
        // until we acquire `reaped_reaper` and mark `*reaped = true`, preventing PID reuse
        // from ever racing with `signal_pgrp` (`kill(-pid, ...)`).
        #[cfg(unix)]
        {
            let mut siginfo: libc::siginfo_t = unsafe { std::mem::zeroed() };
            loop {
                // SAFETY: `siginfo` is valid writable memory and `pid` is our direct child.
                let rc = unsafe {
                    libc::waitid(
                        libc::P_PID,
                        pid as libc::id_t,
                        &mut siginfo,
                        libc::WEXITED | libc::WNOWAIT,
                    )
                };
                if rc == 0 {
                    break;
                }
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
        }
        let code = {
            let mut guard = reaped_reaper
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard = true;
            match child.wait() {
                Ok(status) => status
                    .code()
                    .unwrap_or_else(|| status.signal().map(|s| 128 + s).unwrap_or(-1)),
                Err(_) => -1,
            }
        };
        exited_reaper.store(true, Ordering::SeqCst);
        let _ = exit_tx.send(Some(code));
    });

    let process = Arc::new(PtyProcess {
        pid,
        local_child: true,
        exited,
        reaped,
        terminated: AtomicBool::new(false),
        remote_terminate: Mutex::new(None),
        cleanup_guards: Mutex::new(Vec::new()),
    });

    Ok(PtySession {
        master: Arc::new(async_master),
        process,
        exit_rx,
        cancel_rx: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read_until_contains(
        reader: &mut PtyReader,
        needle: &str,
        timeout: Duration,
    ) -> String {
        let mut collected = String::new();
        let mut buf = [0u8; 1024];
        let deadline = tokio::time::Instant::now() + timeout;
        while !collected.contains(needle) {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(
                !remaining.is_zero(),
                "timed out waiting for `{needle}`; got: {collected:?}"
            );
            let n = tokio::time::timeout(remaining, reader.read(&mut buf))
                .await
                .expect("read timeout")
                .expect("pty read error");
            if n == 0 {
                break;
            }
            collected.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        collected
    }

    #[tokio::test]
    async fn local_pty_echo_resize_and_clean_exit() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args([
            "-c",
            "stty -echo; stty size; while IFS= read -r line; do if [ \"$line\" = \"SIZE\" ]; then stty size; elif [ \"$line\" = \"BYE\" ]; then exit 0; else printf 'ECHO:%s\\n' \"$line\"; fi; done",
        ]);
        let session = open_local_pty(&mut cmd, 88, 29).unwrap();
        let (mut reader, mut writer, mut ctrl) = session.split();

        let initial = read_until_contains(&mut reader, "29 88", Duration::from_secs(5)).await;
        assert!(
            initial.contains("29 88"),
            "initial size output: {initial:?}"
        );

        writer.write_all(b"hello-pty-world\n").await.unwrap();
        let echoed =
            read_until_contains(&mut reader, "ECHO:hello-pty-world", Duration::from_secs(5)).await;
        assert!(echoed.contains("ECHO:hello-pty-world"));

        // Resize and verify `stty size` reflects the new dimensions.
        ctrl.resize(132, 44).unwrap();
        writer.write_all(b"SIZE\n").await.unwrap();
        let resized = read_until_contains(&mut reader, "44 132", Duration::from_secs(5)).await;
        assert!(resized.contains("44 132"), "resized output: {resized:?}");

        // Verify clamping bounds (`0` -> `1`, `9999` -> `500`/`200`).
        ctrl.resize(9999, 9999).unwrap();
        writer.write_all(b"SIZE\n").await.unwrap();
        let clamped_max = read_until_contains(&mut reader, "200 500", Duration::from_secs(5)).await;
        assert!(clamped_max.contains("200 500"));

        ctrl.resize(0, 0).unwrap();
        writer.write_all(b"SIZE\n").await.unwrap();
        let clamped_min = read_until_contains(&mut reader, "1 1", Duration::from_secs(5)).await;
        assert!(clamped_min.contains("1 1"));

        writer.write_all(b"BYE\n").await.unwrap();
        let exit_code = tokio::time::timeout(Duration::from_secs(5), ctrl.wait_exit())
            .await
            .expect("child exit timeout");
        assert_eq!(exit_code, 0);
    }

    #[tokio::test]
    async fn local_pty_drop_and_terminate_reaps_child_cleanly() {
        // Explicit terminate on a long-running child.
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 60"]);
        let mut session = open_local_pty(&mut cmd, 80, 24).unwrap();
        let pid = session.pid();
        assert!(pid > 1);
        tokio::time::timeout(Duration::from_secs(5), session.terminate())
            .await
            .expect("terminate timed out");
        assert!(session.try_exit_code().is_some());

        // Drop without calling terminate should still kill and reap promptly.
        let mut cmd2 = Command::new("/bin/sh");
        cmd2.args(["-c", "sleep 60"]);
        let session2 = open_local_pty(&mut cmd2, 80, 24).unwrap();
        let pid2 = session2.pid() as libc::pid_t;
        drop(session2);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            // SAFETY: signal 0 only checks process existence.
            let alive = unsafe { libc::kill(pid2, 0) } == 0;
            if !alive {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "child pid {pid2} still alive after PTY drop"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
}
