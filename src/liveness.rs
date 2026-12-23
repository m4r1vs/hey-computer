//! Notices that the peer of a WebSocket has gone silent, long before TCP does.
//!
//! A computer that loses its network ends no connection. TCP goes on sending
//! for about 15 minutes before it gives up, and with a reverse proxy in
//! between the socket at hand ends at the proxy, so that no option of that
//! socket (keepalive, `TCP_USER_TIMEOUT`) can see the other computer. Only an
//! answer from there can, so whoever watches a link sends WebSocket pings:
//! every peer answers those already, whatever its version.
//!
//! What counts is bytes, not messages. A receiver sees nothing of a message
//! until all of it is there, and a file on a slow link takes minutes.
//! [`Metered`] counts the bytes that show a living peer:
//!
//! - anything that was read;
//! - a write that had to wait and then went through. The buffers were full,
//!   and only a peer that takes data empties them. A write that did not have
//!   to wait says nothing: it went into a buffer.
//!
//! [`Watch`] looks at that count at every tick. A tick that finds it unchanged
//! is quiet, and [`LinkTiming::quiet_ticks`] of them in a row mean silence.
//! Ticks are counted and not the time that passed: a process that was stopped,
//! or a laptop that slept, finds one quiet tick and not a verdict.
//!
//! Host-node links are watched by both sides, and a client watches its own
//! streams. The server neither watches nor pings a phone: a phone that sleeps
//! is silent for long, and a ping would wake its radio.

use std::io::{self, IoSlice};
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use futures_util::{Sink, SinkExt};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::{Instant, Interval, MissedTickBehavior};

/// When a silent peer is given up. Tests shorten it.
#[derive(Debug, Clone, Copy)]
pub struct LinkTiming {
    /// How often the link is looked at, and pinged.
    pub tick: Duration,
    /// How many ticks in a row may find nothing before the peer counts as
    /// silent. TCP waits longer with each repeat, so an outage delays the
    /// first byte after it by up to its own length: fewer ticks would end
    /// links that are about to recover.
    pub quiet_ticks: u32,
}

impl Default for LinkTiming {
    /// Silence is noticed after 45 to 60 seconds.
    fn default() -> Self {
        Self {
            tick: Duration::from_secs(15),
            quiet_ticks: 3,
        }
    }
}

/// The signs of life on one connection, shared between the stream that
/// counts them and the [`Watch`] that reads the count.
#[derive(Debug, Clone, Default)]
pub struct Activity(Arc<AtomicU64>);

impl Activity {
    fn bump(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }

    fn count(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

/// A byte stream that counts what shows a living peer. It belongs below TLS,
/// around the socket itself.
#[derive(Debug)]
pub struct Metered<S> {
    inner: S,
    activity: Activity,
    write_waited: bool,
}

impl<S> Metered<S> {
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            activity: Activity::default(),
            write_waited: false,
        }
    }

    pub fn activity(&self) -> Activity {
        self.activity.clone()
    }

    fn wrote(&mut self, result: &Poll<io::Result<usize>>) {
        match result {
            Poll::Pending => self.write_waited = true,
            Poll::Ready(Ok(n)) if *n > 0 => {
                if std::mem::take(&mut self.write_waited) {
                    self.activity.bump();
                }
            }
            Poll::Ready(_) => {}
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Metered<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, buf);
        if buf.filled().len() > before {
            self.activity.bump();
        }
        result
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Metered<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, buf);
        self.wrote(&result);
        result
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write_vectored(cx, bufs);
        self.wrote(&result);
        result
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// What a tick found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pulse {
    /// Go on, and send a ping now: its answer is what the next tick finds on
    /// a link that is idle otherwise.
    Ping,
    /// The peer has been silent for too long. The link is of no use any more,
    /// and nothing may wait for it, not even a close frame.
    Silent,
}

/// Watches one connection for silence.
#[derive(Debug)]
pub struct Watch {
    activity: Activity,
    seen: u64,
    quiet: u32,
    quiet_ticks: u32,
    interval: Interval,
}

impl Watch {
    pub fn new(activity: Activity, timing: LinkTiming) -> Self {
        let mut interval = tokio::time::interval_at(Instant::now() + timing.tick, timing.tick);
        // Ticks missed while nobody asked must not come all at once.
        interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        Self {
            seen: activity.count(),
            activity,
            quiet: 0,
            quiet_ticks: timing.quiet_ticks,
            interval,
        }
    }

    /// Waits for the next tick. Losing the future loses no tick, so it can be
    /// an arm of a `select!`.
    pub async fn tick(&mut self) -> Pulse {
        self.interval.tick().await;
        let count = self.activity.count();
        if count == self.seen {
            self.quiet += 1;
        } else {
            self.seen = count;
            self.quiet = 0;
        }
        if self.quiet >= self.quiet_ticks {
            Pulse::Silent
        } else {
            Pulse::Ping
        }
    }
}

/// Why a watched send failed.
#[derive(Debug)]
pub enum SendError<E> {
    /// The peer went silent while the message waited to be written.
    Silent,
    Failed(E),
}

/// Sends `message` and keeps watching while the send waits for a slow or dead
/// peer. No ping can overtake a message that is half written, so a slow peer
/// proves itself here by what it takes.
pub async fn send_watched<S, M>(
    sink: &mut S,
    message: M,
    watch: &mut Watch,
) -> Result<(), SendError<S::Error>>
where
    S: Sink<M> + Unpin,
{
    let mut send = pin!(sink.send(message));
    loop {
        tokio::select! {
            biased;
            sent = &mut send => return sent.map_err(SendError::Failed),
            pulse = watch.tick() => match pulse {
                Pulse::Ping => {}
                Pulse::Silent => return Err(SendError::Silent),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
    use tokio_tungstenite::WebSocketStream;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::protocol::Role;

    fn short(tick_ms: u64) -> LinkTiming {
        LinkTiming {
            tick: Duration::from_millis(tick_ms),
            quiet_ticks: 3,
        }
    }

    #[tokio::test]
    async fn reads_and_writes_that_waited_count_and_a_small_write_does_not() {
        let (near, mut far) = tokio::io::duplex(8);
        let mut near = Metered::new(near);
        let activity = near.activity();

        near.write_all(b"1234").await.unwrap();
        near.flush().await.unwrap();
        assert_eq!(activity.count(), 0, "it only went into the buffer");

        // The buffer takes four more bytes. The rest waits for the peer.
        {
            let mut write = pin!(near.write_all(b"5678abcd"));
            assert!((&mut write).now_or_never().is_none());
            assert_eq!(activity.count(), 0, "a write that waits proves nothing");
            let mut taken = [0u8; 8];
            far.read_exact(&mut taken).await.unwrap();
            write.await.unwrap();
        }
        assert_eq!(activity.count(), 1, "the peer took data");

        far.write_all(b"x").await.unwrap();
        let mut byte = [0u8; 1];
        near.read_exact(&mut byte).await.unwrap();
        assert_eq!(activity.count(), 2);

        // The end of the stream is no sign of life.
        drop(far);
        assert_eq!(near.read(&mut byte).await.unwrap(), 0);
        assert_eq!(activity.count(), 2);
    }

    #[tokio::test]
    async fn only_quiet_ticks_in_a_row_mean_silence() {
        let activity = Activity::default();
        let mut watch = Watch::new(activity.clone(), short(5));
        assert_eq!(watch.tick().await, Pulse::Ping);
        assert_eq!(watch.tick().await, Pulse::Ping);
        activity.bump();
        assert_eq!(watch.tick().await, Pulse::Ping);
        assert_eq!(watch.tick().await, Pulse::Ping);
        assert_eq!(watch.tick().await, Pulse::Ping);
        assert_eq!(watch.tick().await, Pulse::Silent);
    }

    #[tokio::test]
    async fn a_long_stall_is_one_quiet_tick() {
        let mut watch = Watch::new(Activity::default(), short(400));
        tokio::time::sleep(Duration::from_millis(2000)).await;
        assert_eq!(watch.tick().now_or_never(), Some(Pulse::Ping));
        assert_eq!(watch.quiet, 1);
        assert_eq!(watch.tick().now_or_never(), None, "the others are dropped");
    }

    async fn metered_ws(
        buffer: usize,
        timing: LinkTiming,
    ) -> (WebSocketStream<Metered<DuplexStream>>, Watch, DuplexStream) {
        let (near, far) = tokio::io::duplex(buffer);
        let near = Metered::new(near);
        let watch = Watch::new(near.activity(), timing);
        let ws = WebSocketStream::from_raw_socket(near, Role::Client, None).await;
        (ws, watch, far)
    }

    #[tokio::test]
    async fn a_send_to_a_peer_that_takes_nothing_is_given_up() {
        let (mut ws, mut watch, _far) = metered_ws(1024, short(10)).await;
        let sent = send_watched(&mut ws, Message::binary(vec![0; 64 * 1024]), &mut watch).await;
        assert!(matches!(sent, Err(SendError::Silent)), "{sent:?}");
    }

    #[tokio::test]
    async fn a_send_to_a_slow_peer_goes_through() {
        // 128 pieces with 10 ms between them take longer than several limits
        // of 300 ms.
        let (mut ws, mut watch, mut far) = metered_ws(1024, short(100)).await;
        let peer = tokio::spawn(async move {
            let mut taken = 0;
            let mut piece = [0u8; 1024];
            while taken < 128 * 1024 {
                tokio::time::sleep(Duration::from_millis(10)).await;
                taken += far.read(&mut piece).await.unwrap();
            }
            far
        });
        let sent = send_watched(&mut ws, Message::binary(vec![0; 128 * 1024]), &mut watch).await;
        assert!(sent.is_ok(), "{sent:?}");
        peer.await.unwrap();
    }
}
