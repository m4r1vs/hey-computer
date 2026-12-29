//! The settings file (`--settings FILE`, JSON), which the Home Manager module writes.
//!
//! What a menu starts or reads besides the daemon is named here with its whole path. The menus run
//! in the service of the shell, whose environment has neither the user's `PATH` nor its other
//! variables. Everything is optional; without a program, what needs it is not offered.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

/// How a schedule is called and drawn, for one whose name does not say it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScheduleLook {
    pub title: Option<String>,
    /// Name of an icon of the shell.
    pub icon: Option<String>,
}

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
    /// Pictures of the field of `ask`, by the name in `HEY_COMPUTER_POSE`. Drawn as they are.
    pub poses: BTreeMap<String, PathBuf>,
    /// By the name of the schedule.
    pub schedules: BTreeMap<String, ScheduleLook>,
    /// Run after the menu changed something, so that a bar shows it at once.
    pub wake: Vec<String>,
    /// The context of `ask` comes from these three.
    pub hyprctl: Option<PathBuf>,
    pub tmux: Option<PathBuf>,
    pub ya: Option<PathBuf>,
    /// Opens a link, `xdg-open`.
    pub open: Option<PathBuf>,
    /// The Obsidian vault, for links to its notes. Its last part is the name of the vault; it does
    /// not have to exist on this machine.
    pub vault: Option<PathBuf>,
    /// Keys that nothing above reads.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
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
    fn everything_is_optional_and_nothing_is_lost() {
        let empty: Settings = serde_json::from_str("{}").unwrap();
        assert!(empty.program().ends_with("hey-computer"));
        assert!(empty.wake.is_empty() && empty.extra.is_empty());

        let settings: Settings = serde_json::from_str(
            r#"{
                "config": "/etc/hc.toml", "program": "/bin/hc", "hyprctl": null, "tmux": "/bin/tmux",
                "poses": {"sleepy": "/pictures/sleepy.png"},
                "schedules": {"water-plants": {"title": "Water the Plants", "icon": "tablet"}},
                "wake": ["/bin/true", "now"], "greeting": {"loud": true}
            }"#,
        )
        .unwrap();
        assert_eq!(settings.program(), Path::new("/bin/hc"));
        assert_eq!(settings.hyprctl, None);
        assert_eq!(
            settings.schedules["water-plants"].title.as_deref(),
            Some("Water the Plants")
        );
        assert_eq!(settings.poses.len(), 1);
        assert_eq!(settings.extra["greeting"]["loud"], true);
    }
}
