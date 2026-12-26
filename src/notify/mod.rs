//! Every notification of hey-computer, on every device.
//!
//! An event ([`Presentation`](crate::present::Presentation)) becomes a finished
//! notification in one place, [`compose`]: title, body, buttons, urgency and how
//! long it stays. The result travels as a
//! [`NodePresentation`](crate::protocol::NodePresentation), so the daemon, a host
//! node, the Mac app and a phone all show the same thing.
//!
//! **Only `compose` decides wording and buttons.** What displays a notification
//! may leave out a button it cannot offer (no viewer, no clipboard), but never
//! adds or rewords one.
//!
//! - [`linux`] is the only code that runs `notify-send`: which popup replaces
//!   which, throttling of live status, waiting for clicks.
//! - [`macos`] hands the notification to the Mac app over its control socket.
//!   There is no other way to show one on a Mac, so if the app is not running,
//!   showing fails and the server looks for another device.
//! - [`actions`] is what a click does. Copying and opening happen on the machine
//!   that was clicked; answers go to its local socket, which a host node proxies
//!   to the server.

pub mod actions;
pub mod compose;
pub mod linux;
pub mod macos;

use std::path::PathBuf;

use crate::config::Present as PresentConfig;
use crate::protocol::NodePresentation;

/// The name every notification is sent under. `notify_filter` recognises it, so
/// that Computer does not react to its own notifications.
pub const APP_NAME: &str = "Hey Computer";
/// The icon theme entry installed by the package `icons`.
pub const ICON_NAME: &str = "hey-computer";

/// A composed notification with what only the machine that composed it knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub item: NodePresentation,
    /// Icon theme name or path (Linux only; macOS draws the icon of the app).
    pub icon: String,
    /// Show it only in place of a popup that is still up, to bring that one to an end.
    pub only_replace: bool,
    /// The answer as already written for the viewer.
    pub document: Option<PathBuf>,
    /// Lets the daemon record which button of a draft was used.
    pub draft_token: Option<String>,
}

impl From<NodePresentation> for Notification {
    fn from(item: NodePresentation) -> Self {
        Self {
            item,
            icon: ICON_NAME.to_string(),
            only_replace: false,
            document: None,
            draft_token: None,
        }
    }
}

/// Show one notification on this machine without a daemon, and without waiting
/// for a click. For the command line.
pub async fn show_once(config: &PresentConfig, notification: &Notification) -> Result<(), String> {
    if cfg!(target_os = "macos") && config.notifier.is_empty() && config.notifications {
        return macos::show(&notification.item).await;
    }
    linux::show_once(config, notification, None)
        .await
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_name_matches_shared_copy() {
        assert_eq!(APP_NAME, crate::copy::shared().brand.app);
    }
}
