//! The schedules, as cards with their next time.

use super::shell::Shell;
use super::tools::Tools;
use super::{End, Menu};

/// Whether the menu is built. The Home Manager module reads this line and registers it then.
pub const READY: bool = false;

pub async fn run(_tools: &Tools, shell: &mut Shell, parent: Option<&str>) -> End {
    super::stub(Menu::Schedules, shell, parent).await
}
