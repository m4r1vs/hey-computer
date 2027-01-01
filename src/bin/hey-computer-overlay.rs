//! Where you ask Computer on Linux. All of it is in [`hey_computer::overlay`].

fn main() -> anyhow::Result<std::process::ExitCode> {
    hey_computer::overlay::run()
}
