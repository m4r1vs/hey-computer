//! The coding sessions of all machines, live ones first.

use super::shell::Shell;
use super::tools::Tools;
use super::{End, Menu};

/// Whether the menu is built. The Home Manager module reads this line and registers it then.
pub const READY: bool = false;

pub async fn run(_tools: &Tools, shell: &mut Shell, parent: Option<&str>) -> End {
    super::stub(Menu::Coding, shell, parent).await
}
