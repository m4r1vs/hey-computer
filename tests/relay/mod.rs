//! A TCP relay between a client and the test server, to break the network
//! between them without either of them being told. TLS passes through it.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // Each test file uses some of them.
pub enum Network {
    Up,
    /// At most this many bytes every 10 ms, in each direction.
    Slow(usize),
    /// Connections stay open and nothing passes, as when a computer loses its
    /// network. New ones are accepted and as silent.
    Silent,
    /// Connections end, and new ones end at once.
    Down,
}

pub struct Relay {
    port: u16,
    network: Arc<watch::Sender<Network>>,
    cuts: Arc<watch::Sender<()>>,
    accept: tokio::task::JoinHandle<()>,
}

#[allow(dead_code)] // Each test file uses some of them.
impl Relay {
    /// Starts a relay to the port of `url`.
    pub async fn to(url: &str) -> Self {
        let target = url::Url::parse(url).unwrap().port().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let network = Arc::new(watch::Sender::new(Network::Up));
        let cuts = Arc::new(watch::Sender::new(()));
        let (state, cut) = (Arc::clone(&network), Arc::clone(&cuts));
        let accept = tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                tokio::spawn(relay(client, target, state.subscribe(), cut.subscribe()));
            }
        });
        Self {
            port,
            network,
            cuts,
            accept,
        }
    }

    /// The address to use in place of the server's.
    pub fn url(&self) -> String {
        format!("https://localhost:{}", self.port)
    }

    pub fn set(&self, network: Network) {
        self.network.send_replace(network);
    }

    /// The network is back after so long that every connection from before is
    /// gone, with all that was on its way.
    pub fn recover(&self) {
        self.cuts.send_replace(());
        self.set(Network::Up);
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.accept.abort();
        self.network.send_replace(Network::Down);
    }
}

async fn relay(
    client: TcpStream,
    target: u16,
    mut network: watch::Receiver<Network>,
    mut cut: watch::Receiver<()>,
) {
    if *network.borrow() == Network::Down {
        return;
    }
    let Ok(server) = TcpStream::connect(("127.0.0.1", target)).await else {
        return;
    };
    let (client_read, client_write) = client.into_split();
    let (server_read, server_write) = server.into_split();
    let down = network.clone();
    tokio::select! {
        // First, so that nothing passes once the network is back.
        biased;
        _ = cut.changed() => {}
        _ = network.wait_for(|now| *now == Network::Down) => {}
        _ = pump(client_read, server_write, down.clone()) => {}
        _ = pump(server_read, client_write, down) => {}
    }
}

async fn pump(
    mut from: OwnedReadHalf,
    mut to: OwnedWriteHalf,
    mut network: watch::Receiver<Network>,
) {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let passes = |now: &Network| *now != Network::Silent;
        let Ok(now) = network.wait_for(passes).await.map(|now| *now) else {
            return;
        };
        let most = match now {
            Network::Slow(bytes) => {
                tokio::time::sleep(Duration::from_millis(10)).await;
                bytes.min(buf.len())
            }
            Network::Up | Network::Silent | Network::Down => buf.len(),
        };
        let read = tokio::select! {
            read = from.read(&mut buf[..most]) => read,
            // Look again at what may pass now.
            _ = network.changed() => continue,
        };
        let Ok(n @ 1..) = read else {
            return;
        };
        // What was read while the network went silent waits for its return.
        if network.wait_for(passes).await.is_err() {
            return;
        }
        if to.write_all(&buf[..n]).await.is_err() {
            return;
        }
    }
}
