//! What the menus ask the daemon, and what they say when it does not answer.
//!
//! Every request has a limit, and every failure is a [`Failure`] that a person can read. A menu
//! shows it above the rows it has and never takes "offline" for "empty". The way to the daemon is
//! looked up again for each request (see [`Transport::through_node`]), except for a direct
//! connection to a server, which is kept.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::config::Config;
use crate::copy;
use crate::ipc::NotRunning;
use crate::protocol::{FailReason, Reply, Request};
use crate::store::{HistoryFeed, TurnRecord};
use crate::transport::Transport;

/// For the answer to a request.
pub const LIMIT: Duration = Duration::from_secs(5);

/// Why a request came to nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    NotRunning,
    Locked,
    /// This machine's node runs, but has no connection to its server.
    Offline,
    Unanswered,
    /// The daemon may have got it, so doing it again could do it twice.
    Unsure,
    /// In words of the daemon or of the system.
    Said(String),
}

impl std::error::Error for Failure {}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let copy = copy::shared();
        f.write_str(match self {
            Self::NotRunning => &copy.fail.agent_down,
            Self::Locked => &copy.menus.failure.locked,
            Self::Offline => &copy.menus.failure.offline,
            Self::Unanswered => &copy.menus.failure.unanswered,
            Self::Unsure => &copy.fail.may_have_arrived,
            Self::Said(words) => words,
        })
    }
}

impl Failure {
    /// The words of an `error` reply.
    fn said(message: String) -> Self {
        if message == crate::node::NOT_CONNECTED {
            Self::Offline
        } else if message == crate::node::LOST_IN_FLIGHT {
            Self::Unsure
        } else {
            Self::Said(message)
        }
    }

    /// Of a request that got no reply.
    fn of(error: &anyhow::Error, transport: &Transport) -> Self {
        // Can have parts of a reply in it.
        tracing::debug!("the daemon: {error:#}");
        if error.is::<NotRunning>() {
            Self::NotRunning
        } else if transport.is_direct_remote()
            && !error
                .chain()
                .any(|cause| cause.is::<tokio::time::error::Elapsed>())
        {
            Self::Offline
        } else {
            Self::Unanswered
        }
    }
}

type Answer<T> = Result<T, Failure>;

/// The daemon as the menus see it.
#[derive(Clone)]
pub struct Daemon {
    config: Arc<Config>,
    limit: Duration,
    /// The connection to a server, once there is one.
    direct: Arc<Mutex<Option<Transport>>>,
    /// That of a test, which must not look for the real daemon.
    fixed: Option<Transport>,
}

impl Daemon {
    pub fn new(config: Arc<Config>) -> Self {
        Self {
            config,
            limit: LIMIT,
            direct: Arc::default(),
            fixed: None,
        }
    }

    /// The daemon of a test.
    #[cfg(test)]
    pub fn at(config: Arc<Config>, transport: Transport, limit: Duration) -> Self {
        Self {
            config,
            limit,
            direct: Arc::default(),
            fixed: Some(transport),
        }
    }

    pub fn transport(&self) -> Answer<Transport> {
        if let Some(fixed) = &self.fixed {
            return Ok(fixed.clone());
        }
        let mut direct = self.direct.lock().expect("no menu panics with it");
        if let Some(kept) = &*direct {
            return Ok(Transport::through_node(&self.config).unwrap_or_else(|| kept.clone()));
        }
        let transport = Transport::resolve(&self.config, None, false)
            .map_err(|error| Failure::Said(format!("{error:#}")))?;
        if transport.is_direct_remote() {
            *direct = Some(transport.clone());
        }
        Ok(transport)
    }

    /// Never returns an `error` or `failed` reply; these are failures.
    pub async fn request(&self, request: &Request) -> Answer<Reply> {
        let transport = self.transport()?;
        let started = std::time::Instant::now();
        let reply = tokio::time::timeout(self.limit, transport.request(request)).await;
        tracing::debug!("{} took {:?}", request.kind_name(), started.elapsed());
        match reply {
            Err(_) => Err(Failure::Unanswered),
            Ok(Err(error)) => Err(Failure::of(&error, &transport)),
            Ok(Ok(Reply::Error { message })) => Err(Failure::said(message)),
            Ok(Ok(Reply::Failed {
                reason: FailReason::KeyringLocked,
                ..
            })) => Err(Failure::Locked),
            Ok(Ok(Reply::Failed { message, .. })) => Err(Failure::said(message)),
            Ok(Ok(reply)) => Ok(reply),
        }
    }

    /// Active threads and the latest conversations, in the order to show them.
    pub(crate) async fn history(&self, limit: usize) -> Answer<HistoryFeed> {
        let request = Request::HistoryFeed {
            limit: Some(limit),
            lane: None,
            no_threads: false,
            include_failed: true,
            include_suppressed: false,
            include_hidden: false,
            project_slug: None,
            since_ms: None,
            query: None,
        };
        match self.request(&request).await? {
            Reply::HistoryFeed {
                now_ms,
                items,
                active_threads,
            } => Ok(HistoryFeed {
                now_ms,
                query: None,
                active_threads,
                items,
            }),
            other => Err(unexpected(&other)),
        }
    }

    /// A turn with its whole question and answer.
    pub(crate) async fn turn(&self, id: u64) -> Answer<Option<TurnRecord>> {
        match self.request(&Request::TurnGet { id }).await? {
            Reply::Turn { turn } => Ok(turn.map(|turn| *turn)),
            other => Err(unexpected(&other)),
        }
    }

    /// `None` if there was nothing to cancel any more.
    pub(crate) async fn cancel(&self, conversation_id: u64) -> Answer<Option<u64>> {
        let request = Request::Cancel {
            id: Some(conversation_id),
            keep_coding: false,
        };
        match self.request(&request).await? {
            Reply::Cancelled { id } => Ok(id),
            other => Err(unexpected(&other)),
        }
    }

    /// Answers what a conversation asks.
    pub(crate) async fn answer(&self, conversation_id: u64, answer: String) -> Answer<()> {
        let request = Request::AnswerQuestion {
            conversation_id,
            answer,
        };
        match self.request(&request).await? {
            Reply::Ok { .. } => Ok(()),
            other => Err(unexpected(&other)),
        }
    }
}

/// A reply that does not fit the request, from a daemon of another version.
fn unexpected(reply: &Reply) -> Failure {
    tracing::debug!("unexpected reply: {reply:?}");
    Failure::Unanswered
}

#[cfg(test)]
mod tests {
    use super::super::test::{Bench, FakeDaemon};
    use super::*;

    #[tokio::test]
    async fn failures_are_said_in_plain_words() {
        let bench = Bench::new("daemon-failures");
        let mut fake = FakeDaemon::start(&bench);
        let daemon = bench.tools(&fake).daemon;

        for (message, failure, words) in [
            (
                crate::node::NOT_CONNECTED,
                Failure::Offline,
                "Computer is offline",
            ),
            (
                crate::node::LOST_IN_FLIGHT,
                Failure::Unsure,
                "Connection lost. Your message may have arrived.",
            ),
            (
                "turn not found",
                Failure::Said("turn not found".to_string()),
                "turn not found",
            ),
        ] {
            fake.refuse(message);
            let said = daemon.cancel(41).await.unwrap_err();
            assert_eq!(said, failure);
            assert_eq!(said.to_string(), words);
        }

        fake.answer(|_| {
            Some(Reply::Failed {
                id: 1,
                reason: FailReason::KeyringLocked,
                message: "the keyring is locked".to_string(),
            })
        });
        let said = daemon.cancel(41).await.unwrap_err();
        assert_eq!(said.to_string(), "Computer is locked");

        // Of another version, which answers something else.
        fake.answer(|_| Some(Reply::Accepted { id: 1 }));
        assert_eq!(daemon.cancel(41).await, Err(Failure::Unanswered));

        fake.limit = Duration::from_millis(50);
        fake.hang();
        let hasty = bench.tools(&fake).daemon;
        let said = hasty.cancel(41).await.unwrap_err();
        assert_eq!(said.to_string(), "Computer did not answer");

        fake.stop();
        let said = daemon.cancel(41).await.unwrap_err();
        assert_eq!(said.to_string(), "Computer is not running");
    }

    #[tokio::test]
    async fn lists_have_what_the_command_line_shows() {
        let bench = Bench::new("daemon-lists");
        let fake = FakeDaemon::start(&bench);
        let daemon = bench.tools(&fake).daemon;

        let history = daemon.history(60).await.unwrap();
        assert_eq!((history.active_threads.len(), history.items.len()), (3, 3));
        let turn = daemon.turn(40).await.unwrap().unwrap();
        assert!(turn.answer.ends_with("Knead it less."));
        assert_eq!(daemon.turn(9).await.unwrap(), None);
        assert_eq!(daemon.cancel(41).await, Ok(Some(41)));
    }
}
