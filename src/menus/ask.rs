//! Asking Computer: a field, below it what the question is about.

use super::shell::Shell;
use super::tools::Tools;
use super::{About, End, Menu};

/// Whether the menu is built. The Home Manager module reads this line and registers it then.
pub const READY: bool = false;

/// `about` is what another menu gave; without it the arguments and variables of the caller count,
/// and the files that a file manager on the screen points at (`context`).
pub async fn run(
    _tools: &Tools,
    shell: &mut Shell,
    parent: Option<&str>,
    _about: Option<About>,
) -> End {
    super::stub(Menu::Ask, shell, parent).await
}
