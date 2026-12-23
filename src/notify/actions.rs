//! What happens when a notification button is clicked on this machine.

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use crate::config::Present as PresentConfig;
use crate::ipc;
use crate::notify::Notification;
use crate::present;
use crate::protocol::{DraftAction, NotificationActionId as Action, Request};

/// Something to open in the viewer.
#[derive(Debug, Clone)]
pub struct Open {
    pub notification: Notification,
    /// Put the cursor where the reply goes.
    pub focus_composer: bool,
}

/// Opens the viewer. The daemon and a host node start it differently.
pub type Opener = Arc<dyn Fn(Open) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// What a click needs to know about this machine.
#[derive(Clone)]
pub struct Context {
    pub config: PresentConfig,
    /// The socket of the daemon or of the host node, if not the default one.
    pub socket: Option<PathBuf>,
    /// `None` if there is no viewer here.
    pub opener: Option<Opener>,
}

impl Context {
    /// Whether this machine can carry out `action` for `notification`.
    pub fn offers(&self, notification: &Notification, action: Action) -> bool {
        match action {
            Action::Yes | Action::No | Action::Details | Action::Dismiss => true,
            Action::Reply => !self.config.reply_command.is_empty() || self.opener.is_some(),
            Action::Copy => {
                !self.config.clipboard.is_empty() && !notification.item.full_text().is_empty()
            }
            Action::Open | Action::Edit => self.opener.is_some(),
        }
    }

    pub async fn run(&self, notification: Notification, action: Action) {
        match action {
            Action::Yes => self.answer(&notification, "Yes").await,
            Action::No => self.answer(&notification, "No").await,
            Action::Reply => self.reply(notification, None).await,
            Action::Details => {
                let prefix = notification
                    .item
                    .conversation_id
                    .map(|id| format!("Details for #{id}..."));
                self.reply(notification, prefix).await;
            }
            Action::Open => self.open(notification, false).await,
            Action::Copy if notification.draft_token.is_none() => {
                self.copy(notification.item.full_text()).await;
            }
            Action::Copy | Action::Edit | Action::Dismiss => self.draft(notification, action).await,
        }
    }

    fn socket(&self) -> Option<PathBuf> {
        self.socket.clone().or_else(|| ipc::socket_path(None).ok())
    }

    async fn copy(&self, text: &str) {
        // A failure is reported by the clipboard code itself.
        let _ = present::copy_to_clipboard(&self.config, text).await;
    }

    async fn open(&self, notification: Notification, focus_composer: bool) {
        if let Some(opener) = &self.opener {
            opener(Open {
                notification,
                focus_composer,
            })
            .await;
        }
    }

    async fn reply(&self, notification: Notification, prompt_prefix: Option<String>) {
        match notification.item.conversation_id {
            Some(id) if !self.config.reply_command.is_empty() => {
                let socket: Option<&Path> = self.socket.as_deref();
                present::spawn_reply_command(&self.config, id, prompt_prefix.as_deref(), socket);
            }
            _ => self.open(notification, true).await,
        }
    }

    async fn answer(&self, notification: &Notification, answer: &str) {
        let Some(conversation_id) = notification.item.conversation_id else {
            return;
        };
        let Some(socket) = self.socket() else {
            tracing::warn!(conversation_id, "no socket to answer the question on");
            return;
        };
        let request = Request::AnswerQuestion {
            conversation_id,
            answer: answer.to_string(),
        };
        if let Err(e) = ipc::request(&socket, &request).await {
            tracing::warn!(conversation_id, "answering the question failed: {e:#}");
        }
    }

    /// With a token, the daemon on this machine acts and records what was used.
    /// Without one (on a host node) it has to happen here: that request would
    /// use the clipboard and the viewer of the server.
    async fn draft(&self, notification: Notification, action: Action) {
        let draft_action = match action {
            Action::Copy => DraftAction::Copy,
            Action::Edit => DraftAction::Edit,
            _ => DraftAction::Dismiss,
        };
        if let Some(token) = notification.draft_token.clone()
            && let Some(socket) = self.socket()
        {
            let request = Request::DraftResume {
                token,
                action: draft_action,
            };
            if ipc::request(&socket, &request).await.is_ok() {
                return;
            }
        }
        if matches!(action, Action::Copy | Action::Edit) {
            self.copy(notification.item.full_text()).await;
        }
        if action == Action::Edit {
            self.open(notification, true).await;
        }
    }
}
