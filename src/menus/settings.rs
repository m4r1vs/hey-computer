//! The settings file (`--settings FILE`, JSON), which the Home Manager module writes.
//!
//! What a menu starts or reads besides the daemon is named here with its whole path. The menus run
//! in the service of the shell, whose environment has neither the user's `PATH` nor its other
//! variables. Everything is optional; without a program, what needs it is not offered.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Configuration of hey-computer, else the user's own.
    pub config: Option<PathBuf>,
    /// The program `hey-computer`, else the one next to this program.
    pub program: Option<PathBuf>,
    /// Put before every program that outlives the menu, such as `systemd-run --user --scope --`.
    /// Without it a restart of the shell would end them.
    pub scope: Vec<String>,
    /// Run after the menu changed something, so that a bar shows it at once.
    pub wake: Vec<String>,
    /// From these three the overlay knows what a question is about.
    pub hyprctl: Option<PathBuf>,
    pub tmux: Option<PathBuf>,
    pub ya: Option<PathBuf>,
}

impl Settings {
    pub fn load(path: &Path) -> Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
    }

    pub fn program(&self) -> PathBuf {
        self.program.clone().unwrap_or_else(|| {
            std::env::current_exe()
                .unwrap_or_default()
                .with_file_name("hey-computer")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_optional() {
        let empty: Settings = serde_json::from_str("{}").unwrap();
        assert!(empty.program().ends_with("hey-computer"));
        assert!(empty.wake.is_empty());

        let settings: Settings = serde_json::from_str(
            r#"{
                "config": "/etc/hc.toml", "program": "/bin/hc", "hyprctl": null, "tmux": "/bin/tmux",
                "wake": ["/bin/true", "now"]
            }"#,
        )
        .unwrap();
        assert_eq!(settings.program(), Path::new("/bin/hc"));
        assert_eq!(settings.hyprctl, None);
    }
}
