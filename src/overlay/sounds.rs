//! The two short sounds: the microphone is open, and the words are on their way.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy)]
pub enum Sound {
    Listen,
    Sent,
}

pub struct Sounds(Option<PathBuf>);

impl Sounds {
    pub fn new(on: bool, assets: &Path) -> Self {
        Self(on.then(|| assets.join("sounds")))
    }

    pub fn play(&self, sound: Sound) {
        let Some(dir) = &self.0 else { return };
        let file = dir.join(match sound {
            Sound::Listen => "listen.wav",
            Sound::Sent => "sent.wav",
        });
        let played = Command::new("pw-play")
            .arg(file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match played {
            Ok(mut player) => {
                std::thread::spawn(move || player.wait());
            }
            Err(error) => tracing::warn!("a sound was not played: {error}"),
        }
    }
}
