//! The program is `hey_computer::cli`.
//!
//! In the library, because rustc compiles the body of an `async fn` in the crate that awaits it: here,
//! the daemon and the node would be compiled after the library instead of in parallel with it, and
//! again in full after every change.

use std::process::ExitCode;

fn main() -> ExitCode {
    hey_computer::cli::main()
}
