//! How other programs open the field: `hey-computer-overlay ask` connects to the socket of the service and
//! says what the question is about.
//!
//! It returns when the service has copied the files, because some callers delete theirs then. With
//! `--wait` it returns when the field is closed, and fails if nothing was asked.

use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc;

use anyhow::{Context, Result, bail};
use clap::Args;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;

use crate::attachments::{MAX_ATTACHMENTS, MAX_TOTAL_RAW_BYTES};
use crate::copy;
use crate::menus::context::{Folder, Places};
use crate::protocol::AttachmentKind;

/// Most of it can also come from a variable `HEY_COMPUTER_…`, which is easier for a script.
#[derive(Debug, Clone, Default, Args, Serialize, Deserialize)]
#[serde(default)]
pub struct Ask {
    /// The conversation or turn to reply to.
    #[arg(value_name = "ID")]
    pub id: Option<String>,
    /// The same.
    #[arg(long, value_name = "ID", conflicts_with = "id")]
    pub reply_to: Option<String>,
    /// Interrupt what runs there, instead of waiting for it.
    #[arg(long)]
    pub interrupt: bool,
    /// A text file to take along.
    #[arg(long = "file", value_name = "FILE")]
    pub files: Vec<PathBuf>,
    /// An image to take along.
    #[arg(long = "image", value_name = "FILE")]
    pub images: Vec<PathBuf>,
    /// Said in the empty field.
    #[arg(long, value_name = "TEXT")]
    pub placeholder: Option<String>,
    /// Said below it, such as the title of the conversation.
    #[arg(long, value_name = "TEXT")]
    pub context: Option<String>,
    /// What Enter asks as long as nothing is typed.
    #[arg(long, value_name = "TEXT")]
    pub default: Option<String>,
    /// A name for that.
    #[arg(long, value_name = "TEXT")]
    pub default_label: Option<String>,
    /// Return when the field is closed, with an error if nothing was asked.
    #[arg(long)]
    pub wait: bool,
}

/// What a question is about, as the field has it.
#[derive(Debug, Default)]
pub struct Subject {
    pub reply_to: Option<u64>,
    pub interrupt: bool,
    pub files: Vec<(AttachmentKind, PathBuf)>,
    pub placeholder: Option<String>,
    pub hint: Option<String>,
    pub default: Option<String>,
    /// Why nothing can be sent.
    pub problem: Option<String>,
    /// Nothing was said that rules out the files on the screen.
    pub alone: bool,
    /// Has the copies of the files in it.
    pub folder: Option<Folder>,
}

/// Somebody at the door. `closed` is told whether something was asked.
pub struct Caller {
    pub subject: Subject,
    pub closed: mpsc::Sender<bool>,
}

fn socket() -> Result<PathBuf> {
    Ok(crate::ipc::runtime_dir()?.join("hey-computer-overlay.sock"))
}

/// The whole of `hey-computer-overlay ask`.
pub fn ask(mut ask: Ask) -> Result<ExitCode> {
    if std::env::var("HEY_COMPUTER_INTERRUPT").is_ok_and(|on| on == "1") {
        ask.interrupt = true;
    }
    for (name, text) in [
        ("REPLY_TO", &mut ask.reply_to),
        ("PROMPT_PREFIX", &mut ask.placeholder),
        ("CONTEXT", &mut ask.context),
        ("DEFAULT_PROMPT", &mut ask.default),
        ("DEFAULT_LABEL", &mut ask.default_label),
    ] {
        *text = text
            .take()
            .or_else(|| std::env::var(format!("HEY_COMPUTER_{name}")).ok());
    }
    for (name, files) in [
        ("HEY_COMPUTER_ATTACH_FILE", &mut ask.files),
        ("HEY_COMPUTER_ATTACH_IMAGE", &mut ask.images),
    ] {
        files.extend(std::env::var(name).iter().flat_map(|list| paths(list)));
        for file in files {
            *file = std::path::absolute(&file)?;
        }
    }
    let path = socket()?;
    let mut service = UnixStream::connect(&path)
        .with_context(|| format!("no hey-computer-overlay listens at {}", path.display()))?;
    writeln!(service, "{}", serde_json::to_string(&ask)?)?;
    let mut said = BufReader::new(service).lines();
    if said.next().transpose()?.as_deref() != Some("open") {
        bail!("hey-computer-overlay did not open the field");
    }
    if ask.wait && said.next().transpose()?.as_deref() != Some("asked") {
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}

/// Of a variable: one in each line, or with `:` between them if there is only one line.
fn paths(list: &str) -> Vec<PathBuf> {
    let separator = if list.contains('\n') { '\n' } else { ':' };
    let paths = list.split(separator).map(str::trim);
    paths
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// Waits for callers in a thread.
pub fn open(tell: UnboundedSender<Caller>) -> Result<()> {
    let path = socket()?;
    if UnixStream::connect(&path).is_ok() {
        bail!("another hey-computer-overlay is running");
    }
    let _ = std::fs::remove_file(&path);
    let door = UnixListener::bind(&path).with_context(|| format!("binding {}", path.display()))?;
    std::thread::spawn(move || {
        for caller in door.incoming().flatten() {
            let tell = tell.clone();
            std::thread::spawn(move || {
                if let Err(error) = receive(caller, &tell) {
                    tracing::debug!("a caller left: {error:#}");
                }
            });
        }
    });
    Ok(())
}

fn receive(mut caller: UnixStream, tell: &UnboundedSender<Caller>) -> Result<()> {
    let mut line = String::new();
    // Only looked at, so that the one who waits is still connected
    BufReader::new(caller.try_clone()?).read_line(&mut line)?;
    if line.is_empty() {
        // One that looked whether somebody is there
        return Ok(());
    }
    let ask: Ask = serde_json::from_str(&line)?;
    let wait = ask.wait;
    let (closed, told) = mpsc::channel();
    let subject = Subject::from(ask);
    tell.send(Caller { subject, closed })
        .ok()
        .context("closed")?;
    writeln!(caller, "open")?;
    if wait {
        let asked = told.recv().unwrap_or(false);
        writeln!(caller, "{}", if asked { "asked" } else { "closed" })?;
    }
    Ok(())
}

impl From<Ask> for Subject {
    /// Copies files.
    fn from(ask: Ask) -> Self {
        let words = &copy::shared().menus.ask;
        let line = |text: Option<String>| text.filter(|text| !text.trim().is_empty());
        let id = line(ask.id.or(ask.reply_to));
        let default = line(ask.default);
        let label = line(ask.default_label).filter(|_| default.is_some());
        let hint: Vec<String> = [line(ask.context), label.map(|label| format!("↵ {label}"))]
            .into_iter()
            .flatten()
            .collect();
        let mut subject = Self {
            interrupt: ask.interrupt,
            placeholder: line(ask.placeholder),
            hint: (!hint.is_empty()).then(|| hint.join(" · ")),
            alone: id.is_none() && ask.files.is_empty() && ask.images.is_empty(),
            default,
            ..Self::default()
        };
        if let Some(id) = id {
            match id.trim().trim_start_matches('#').parse() {
                Ok(id) => subject.reply_to = Some(id),
                Err(_) => subject.problem = Some(words.no_conversation.replace("{id}", &id)),
            }
        }
        let files = ask
            .files
            .into_iter()
            .map(|file| (AttachmentKind::File, file));
        let images = ask
            .images
            .into_iter()
            .map(|file| (AttachmentKind::Image, file));
        let all: Vec<_> = files.chain(images).collect();
        if all.len() > MAX_ATTACHMENTS {
            let most = MAX_ATTACHMENTS.to_string();
            subject.problem = Some(words.too_many.replace("{n}", &most));
        } else if !all.is_empty()
            && let Err(problem) = subject.take(all)
        {
            subject.problem = Some(problem);
        }
        subject
    }
}

impl Subject {
    fn take(&mut self, files: Vec<(AttachmentKind, PathBuf)>) -> Result<(), String> {
        let said = |error: io::Error| error.to_string();
        let folder = Folder::new(&Places::here().map_err(said)?.runtime).map_err(said)?;
        let mut size = 0;
        for (number, (kind, path)) in files.into_iter().enumerate() {
            let taken = folder.take(number, &path, kind)?;
            size += std::fs::metadata(&taken).map_or(0, |meta| meta.len());
            self.files.push((kind, taken));
        }
        self.folder = Some(folder);
        // The daemon would say it too, but only after the question was typed
        if size > MAX_TOTAL_RAW_BYTES as u64 {
            let most = (MAX_TOTAL_RAW_BYTES >> 20).to_string();
            return Err(copy::shared().menus.ask.too_large.replace("{n}", &most));
        }
        Ok(())
    }

    /// What the empty field says.
    pub fn placeholder(&self) -> String {
        let words = copy::shared();
        let ask = &words.menus.ask;
        let id = self.reply_to.map(|id| id.to_string());
        match (&self.placeholder, id, self.files.len()) {
            (Some(placeholder), ..) => placeholder.clone(),
            (None, Some(id), _) if self.interrupt => ask.nudge.replace("{id}", &id),
            (None, Some(id), _) => ask.reply.replace("{id}", &id),
            (None, None, 0) => words.ask.placeholder.clone(),
            (None, None, 1) => ask.about_one.clone(),
            (None, None, n) => ask.about_many.replace("{n}", &n.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_copied_and_what_is_wrong_is_said() {
        let dir = std::env::temp_dir().join(format!("hc-overlay-door-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("notes.txt");
        std::fs::write(&file, "mock").unwrap();
        let ask = |files: Vec<PathBuf>, id: Option<&str>| {
            Subject::from(Ask {
                files,
                id: id.map(str::to_string),
                ..Ask::default()
            })
        };
        let one = ask(vec![file.clone()], Some("#41"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((one.reply_to, one.alone), (Some(41), false));
        assert_eq!(one.problem, None);
        assert_eq!(std::fs::read_to_string(&one.files[0].1).unwrap(), "mock");

        assert!(ask(vec![file], None).problem.is_some(), "it is gone");
        assert!(ask(Vec::new(), Some("garden")).problem.is_some());
        assert!(ask(Vec::new(), None).alone);
    }

    #[test]
    fn a_variable_can_have_several_files() {
        assert_eq!(paths("/a:/b "), [PathBuf::from("/a"), "/b".into()]);
        assert_eq!(paths("/a:b\n/c\n"), [PathBuf::from("/a:b"), "/c".into()]);
    }
}
