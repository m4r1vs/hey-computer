//! `Request::WidgetPicture`: the picture of a card that is a file of the
//! owner's vault, for a host that has no vault.
//!
//! The request names a card and never a file. The name comes from the daemon's
//! own copy of the card (`widget::stored_picture`), so a caller gets exactly
//! the pictures of the cards that it may read, and who may read a card is who
//! may read its turn (`CallerTrust::may_read_turns`). The vault is data that
//! others can write to, and so is the name on the card. What is sent is
//! therefore only a file
//!
//! - whose real path, with every link followed, is in the vault and leads
//!   through nothing hidden there (`.obsidian`, `.trash`),
//! - that is a picture by its name and by its first bytes. The type that is
//!   sent is that of the bytes. An SVG or an HTML page is a document and is
//!   never sent,
//! - of at most [`crate::protocol::MAX_HOST_FILE_BYTES`].
//!
//! Every other case has one answer, `missing`: no card, another version of it,
//! no vault, no file. A host then draws the card without a picture, and learns
//! nothing about the disk. It holds for that moment: the note may have come
//! before its photo, or the vault may not be mounted.
//!
//! The path is checked and then opened, so whoever can put a link into the
//! vault between the two gets another file sent, if that is a picture. Only a
//! process that writes to the vault on this machine can.
//!
//! A note can embed a file by its name alone, wherever in the vault it is. The
//! names are kept ([`Pictures`]), so that a request does not read the whole
//! vault. A vault that comes from a Mac can have `ü` as two characters where
//! the note has one, which `ls` does not show and Linux tells apart.
//!
//! A message that a running turn took in has an id of its own, and its client
//! gets the cards of that turn under it. So a host may ask with either id, and
//! needs no rule for it (`TurnRecord::taken_by`).
//!
//! On a workstation whose daemon passes requests on to the server, a picture
//! is one frame on the node's only WebSocket, and what comes behind it waits.
//!
//! The log has ids, sizes, the outcome and the kind of an error, never the
//! name of a file.

use std::collections::{HashMap, VecDeque};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use crate::attachments::detect_image_mime;
use crate::daemon::{CallerTrust, DaemonServices};
use crate::node::files::read_regular_file;
use crate::protocol::{Base64Data, Reply, WidgetPictureOutcome as Outcome, WidgetSpec};
use crate::{store, widget};

/// Names that are older than this are read again, after the reply. A known name
/// can mean another file by then, one with a shorter path.
const KEPT_FOR: Duration = Duration::from_secs(600);
/// An unknown name makes the vault be read again if it was not just read. A
/// file that comes within this time is `missing` until it is over.
const READ_AGAIN: Duration = Duration::from_secs(10);
/// Pictures that are read and encoded at a time, each up to 24 MiB of memory.
const AT_ONCE: usize = 3;
/// So that a link or a mount in the vault cannot keep the daemon busy.
const MOST_ENTRIES: usize = 200_000;
const MOST_DEEP: usize = 32;

/// A `Request::WidgetPicture`.
pub(crate) struct Wanted {
    pub turn_id: u64,
    pub widget_id: String,
    pub rev: String,
    /// Of the picture that the host has.
    pub etag: Option<String>,
}

struct Picture {
    etag: String,
    mime: &'static str,
    bytes: Vec<u8>,
}

pub(crate) async fn serve(svc: &DaemonServices, wanted: Wanted, trust: &CallerTrust) -> Reply {
    if !trust.may_read_turns() {
        let message = "this caller may not read the pictures of cards".to_string();
        return Reply::Error { message };
    }
    let started = Instant::now();
    let turn_id = wanted.turn_id;
    let reply = match find(svc, wanted).await {
        Ok(reply) => reply,
        Err(e) => {
            tracing::warn!("cannot read the picture of a card of turn {turn_id}: {e:#}");
            missing()
        }
    };
    if let Reply::WidgetPicture {
        outcome,
        data_base64,
        ..
    } = &reply
    {
        tracing::debug!(
            "picture of a card of turn {turn_id}: {outcome:?}, {} bytes in {:?}",
            data_base64.as_ref().map_or(0, Base64Data::decoded_len),
            started.elapsed()
        );
    }
    reply
}

fn missing() -> Reply {
    Reply::WidgetPicture {
        outcome: Outcome::Missing,
        etag: None,
        mime: None,
        data_base64: None,
    }
}

async fn find(svc: &DaemonServices, wanted: Wanted) -> anyhow::Result<Reply> {
    let vault = svc.config.instructions.vault.clone();
    if vault.as_os_str().is_empty() {
        return Ok(missing());
    }
    let turn_id = wanted.turn_id;
    let name = card(svc, turn_id, &wanted.widget_id)
        .await?
        .filter(|spec| widget::revision(&spec.kind, &spec.title, &spec.data) == wanted.rev)
        .and_then(|spec| widget::stored_picture(&spec.kind, &spec.data));
    let Some(name) = name else {
        return Ok(missing());
    };
    let pictures = Arc::clone(&svc.card_pictures);
    let path = {
        let (pictures, vault) = (Arc::clone(&pictures), vault.clone());
        tokio::task::spawn_blocking(move || pictures.path_of(&vault, &name)).await?
    };
    if pictures.is_old() {
        let pictures = Arc::clone(&pictures);
        tokio::task::spawn_blocking(move || pictures.read_again(&vault));
    }
    let path = match path {
        Ok(Some(path)) => path,
        Ok(None) => return Ok(missing()),
        Err(e) => {
            tracing::debug!(
                "cannot look for the picture of a card of turn {turn_id}: {:?}",
                e.kind()
            );
            return Ok(missing());
        }
    };
    // Not around the search: a known name must not wait for those that do not
    // exist.
    let _one_of_few = pictures.at_once.acquire().await?;
    let reply = tokio::task::spawn_blocking(move || match load(&path) {
        Ok(Some(picture)) => picture.into_reply(wanted.etag.as_deref()),
        Ok(None) => missing(),
        Err(kind) => {
            tracing::debug!("cannot read the picture of a card of turn {turn_id}: {kind:?}");
            missing()
        }
    });
    Ok(reply.await?)
}

/// The card `widget_id` that a client got with turn `turn_id`.
async fn card(
    svc: &DaemonServices,
    turn_id: u64,
    widget_id: &str,
) -> anyhow::Result<Option<WidgetSpec>> {
    let of = async |turn_id: u64| {
        // The cards of an answer are stored when it ends, and shown before. In
        // this order, as a turn that is not live any more has been handed to
        // the store.
        if let Some(spec) = svc.handle.live_card(turn_id, widget_id).await {
            return anyhow::Ok((Some(spec), None));
        }
        svc.store.flush().await;
        let state_dir = svc.state_dir.clone();
        let turn = tokio::task::spawn_blocking(move || store::get_turn(&state_dir, turn_id));
        let turn = turn.await??;
        let spec = turn
            .as_ref()
            .and_then(|turn| turn.widgets.iter().find(|w| w.id == widget_id).cloned());
        Ok((spec, turn))
    };
    let (spec, turn) = of(turn_id).await?;
    let taken_by = turn.and_then(|turn| turn.taken_by());
    match (spec, taken_by) {
        (None, Some(by)) => Ok(of(by).await?.0),
        (spec, _) => Ok(spec),
    }
}

fn load(path: &Path) -> Result<Option<Picture>, Option<ErrorKind>> {
    let bytes = read_regular_file(path).map_err(|e| e.kind)?;
    let Some(mime) = detect_image_mime(&bytes) else {
        return Ok(None);
    };
    let etag = hex::encode(&Sha256::digest(&bytes)[..16]);
    Ok(Some(Picture { etag, mime, bytes }))
}

impl Picture {
    fn into_reply(self, known: Option<&str>) -> Reply {
        let is_known = known == Some(self.etag.as_str());
        Reply::WidgetPicture {
            outcome: if is_known {
                Outcome::Unchanged
            } else {
                Outcome::Sent
            },
            etag: Some(self.etag),
            mime: (!is_known).then(|| self.mime.to_string()),
            data_base64: (!is_known).then(|| Base64Data::encode(&self.bytes)),
        }
    }
}

/// Where the pictures of the vault are.
pub(crate) struct Pictures {
    /// Locked only to take the `Arc` or to put one in, never while the vault
    /// is read.
    index: Mutex<Option<Arc<Index>>>,
    /// Held while it is, so that this is done once for all who wait for it.
    reading: Mutex<()>,
    at_once: Semaphore,
}

impl Default for Pictures {
    fn default() -> Self {
        Self {
            index: Mutex::default(),
            reading: Mutex::default(),
            at_once: Semaphore::new(AT_ONCE),
        }
    }
}

struct Index {
    vault: PathBuf,
    read_at: Instant,
    /// The paths in the vault for each name as [`alike`] has it, the shortest
    /// first.
    by_name: HashMap<String, Vec<PathBuf>>,
}

impl Pictures {
    /// The real path of what a note of `vault` embeds as `name`: that very
    /// path, or else the shortest that ends with it.
    fn path_of(&self, vault: &Path, name: &str) -> io::Result<Option<PathBuf>> {
        let vault = std::fs::canonicalize(vault)?;
        if there_is(&vault.join(name)) {
            return inside(&vault, Path::new(name));
        }
        let asked_at = Instant::now();
        let known = self.known(&vault);
        let first = known.as_ref().and_then(|index| index.first(name));
        match (first, &known) {
            // Not the next one if this may not be sent: that would be another
            // picture than the one of the note.
            (Some(path), _) if there_is(&vault.join(path)) => return inside(&vault, path),
            (None, Some(index)) if index.read_at.elapsed() < READ_AGAIN => return Ok(None),
            _ => {}
        }
        match self.read(&vault, asked_at).first(name) {
            Some(path) => inside(&vault, path),
            None => Ok(None),
        }
    }

    fn known(&self, vault: &Path) -> Option<Arc<Index>> {
        let index = self.index.lock().unwrap_or_else(PoisonError::into_inner);
        index.clone().filter(|index| index.vault == vault)
    }

    /// Reads the vault, unless another has done so after `since`.
    fn read(&self, vault: &Path, since: Instant) -> Arc<Index> {
        let _one = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(index) = self.known(vault).filter(|index| index.read_at > since) {
            return index;
        }
        let read = Arc::new(Index::of(vault.to_path_buf(), MOST_ENTRIES));
        *self.index.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&read));
        read
    }

    fn is_old(&self) -> bool {
        let index = self.index.lock().unwrap_or_else(PoisonError::into_inner);
        index
            .as_ref()
            .is_some_and(|index| index.read_at.elapsed() > KEPT_FOR)
    }

    fn read_again(&self, vault: &Path) {
        // Of those who saw that it is old, one is enough.
        let is_read_now = self.reading.try_lock().is_err();
        if is_read_now || !self.is_old() {
            return;
        }
        if let Ok(vault) = std::fs::canonicalize(vault) {
            self.read(&vault, Instant::now());
        }
    }
}

impl Index {
    fn of(vault: PathBuf, most: usize) -> Self {
        let mut by_name: HashMap<String, Vec<PathBuf>> = HashMap::new();
        let mut folders = VecDeque::from([(PathBuf::new(), 0)]);
        let mut entries = 0;
        let mut is_all = true;
        while let Some((folder, depth)) = folders.pop_front() {
            let Ok(list) = std::fs::read_dir(vault.join(&folder)) else {
                continue;
            };
            for entry in list.flatten() {
                entries += 1;
                if entries > most {
                    is_all = false;
                    folders.clear();
                    break;
                }
                let (name, Ok(kind)) = (entry.file_name(), entry.file_type()) else {
                    continue;
                };
                let Some(name) = name.to_str().filter(|name| !name.starts_with('.')) else {
                    continue;
                };
                // A link to a folder is not followed: it can lead to itself.
                if kind.is_dir() {
                    if depth < MOST_DEEP {
                        folders.push_back((folder.join(name), depth + 1));
                    } else {
                        is_all = false;
                    }
                } else if widget::is_picture_name(name) {
                    by_name
                        .entry(alike(name))
                        .or_default()
                        .push(folder.join(name));
                }
            }
        }
        if !is_all {
            tracing::warn!(
                "the vault is too large to look for pictures in all of it: read {entries} entries"
            );
        }
        for paths in by_name.values_mut() {
            paths.sort_by_cached_key(|path| {
                let text = path.to_string_lossy().into_owned();
                (path.components().count(), text.chars().count(), text)
            });
        }
        Self {
            vault,
            read_at: Instant::now(),
            by_name,
        }
    }

    fn first(&self, name: &str) -> Option<&Path> {
        let wanted = alike(name);
        let last = wanted.rsplit('/').next()?;
        let paths = self.by_name.get(last)?;
        let ends = |path: &&PathBuf| {
            let path = alike(&path.to_string_lossy());
            path == wanted || path.ends_with(&format!("/{wanted}"))
        };
        paths.iter().find(ends).map(PathBuf::as_path)
    }
}

fn there_is(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// The real path of `path` in `vault`, if that is a picture there.
fn inside(vault: &Path, path: &Path) -> io::Result<Option<PathBuf>> {
    let real = std::fs::canonicalize(vault.join(path))?;
    let within = real.strip_prefix(vault).ok().and_then(Path::to_str);
    let is_open = within.is_some_and(|within| {
        widget::is_picture_name(within) && !within.split('/').any(|part| part.starts_with('.'))
    });
    Ok(is_open.then_some(real))
}

/// The letters that a file from a Mac can have as two characters, by the mark
/// that is the second one. Those of Western and Central Europe: a table of all
/// would be a dependency.
const MARKED: [(char, &str, &str); 13] = [
    ('\u{300}', "aeiou", "àèìòù"),
    ('\u{301}', "aeiouycnszrl", "áéíóúýćńśźŕĺ"),
    ('\u{302}', "aeiou", "âêîôû"),
    ('\u{303}', "ano", "ãñõ"),
    ('\u{306}', "ag", "ăğ"),
    ('\u{307}', "ez", "ėż"),
    ('\u{308}', "aeiouy", "äëïöüÿ"),
    ('\u{30A}', "au", "åů"),
    ('\u{30B}', "ou", "őű"),
    ('\u{30C}', "cdelnrstz", "čďěľňřšťž"),
    ('\u{326}', "st", "șț"),
    ('\u{327}', "cst", "çşţ"),
    ('\u{328}', "aeiu", "ąęįų"),
];

/// `name` in small letters, with a letter and its mark as one character. Two
/// names that a reader takes for the same are the same then.
fn alike(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars().flat_map(char::to_lowercase) {
        let whole = MARKED
            .iter()
            .find(|(mark, ..)| *mark == ch)
            .and_then(|(_, plain, marked)| {
                let last = out.chars().next_back()?;
                marked.chars().nth(plain.chars().position(|of| of == last)?)
            });
        if let Some(whole) = whole {
            out.pop();
            out.push(whole);
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::MAX_HOST_FILE_BYTES;
    use std::os::unix::fs::symlink;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot a real one";
    const JPEG: &[u8] = b"\xFF\xD8\xFFnot a real one";

    struct Vault(PathBuf);

    impl Vault {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("hc-pictures-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("vault")).unwrap();
            Self(dir)
        }

        fn root(&self) -> PathBuf {
            self.0.join("vault")
        }

        /// `path` is seen from the vault.
        fn put(&self, path: &str, bytes: &[u8]) -> PathBuf {
            let path = self.root().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bytes).unwrap();
            path
        }

        /// The path that `name` leads to, seen from the vault.
        fn find(&self, pictures: &Pictures, name: &str) -> Option<String> {
            let real = pictures.path_of(&self.root(), name).ok()??;
            let root = std::fs::canonicalize(self.root()).unwrap();
            Some(real.strip_prefix(root).unwrap().to_str().unwrap().into())
        }
    }

    impl Drop for Vault {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_name_leads_to_the_shortest_path() {
        let vault = Vault::new("shortest");
        vault.put("Archive/Old/Drinks/Negroni 1.jpg", JPEG);
        vault.put("Attachments/Negroni 1.jpg", JPEG);
        vault.put("Archive/Old/Bun.jpg", JPEG);
        let pictures = Pictures::default();
        for (name, path) in [
            ("Negroni 1.jpg", Some("Attachments/Negroni 1.jpg")),
            ("negroni 1.JPG", Some("Attachments/Negroni 1.jpg")),
            ("Archive/Old/Bun.jpg", Some("Archive/Old/Bun.jpg")),
            ("Old/Bun.jpg", Some("Archive/Old/Bun.jpg")),
            (
                "Drinks/Negroni 1.jpg",
                Some("Archive/Old/Drinks/Negroni 1.jpg"),
            ),
            // The end of a path and not of a name.
            ("rinks/Negroni 1.jpg", None),
            ("1.jpg", None),
            ("Attachments/Bun.jpg", None),
        ] {
            assert_eq!(vault.find(&pictures, name).as_deref(), path, "{name}");
        }
    }

    #[test]
    fn letters_with_marks_are_the_same_however_they_are_written() {
        let vault = Vault::new("marks");
        // As a Mac writes it, and as a keyboard does.
        vault.put("Attachments/Ka\u{308}se Bro\u{308}tchen.jpg", JPEG);
        vault.put("Attachments/Crème Brûlée.jpg", JPEG);
        let pictures = Pictures::default();
        assert!(vault.find(&pictures, "Käse Brötchen.jpg").is_some());
        assert!(
            vault
                .find(&pictures, "Attachments/Käse Brötchen.jpg")
                .is_some()
        );
        assert!(
            vault
                .find(&pictures, "Cre\u{300}me Bru\u{302}le\u{301}e.jpg")
                .is_some()
        );
        assert!(vault.find(&pictures, "Kase Brotchen.jpg").is_none());
        for (whole, plain, mark) in [
            ('ą', 'a', '\u{328}'),
            ('ľ', 'l', '\u{30C}'),
            ('ș', 's', '\u{326}'),
        ] {
            vault.put(&format!("Attachments/x{plain}{mark}.jpg"), JPEG);
            assert_eq!(alike(&format!("{plain}{mark}")), whole.to_string());
        }
        let pictures = Pictures::default();
        for name in ["xą.jpg", "xľ.jpg", "xș.jpg"] {
            assert!(vault.find(&pictures, name).is_some(), "{name}");
        }
        for (_, plain, marked) in MARKED {
            assert_eq!(plain.chars().count(), marked.chars().count(), "{marked}");
        }
        assert_eq!(alike("A\u{30A}\u{301}x\u{308}"), "å\u{301}x\u{308}");
    }

    #[test]
    fn nothing_from_outside_the_vault_is_found() {
        let vault = Vault::new("outside");
        let outside = vault.0.join("private.jpg");
        std::fs::write(&outside, JPEG).unwrap();
        std::fs::create_dir_all(vault.0.join("elsewhere")).unwrap();
        std::fs::write(vault.0.join("elsewhere/far.jpg"), JPEG).unwrap();
        vault.put("Attachments/real.jpg", JPEG);
        vault.put(".trash/gone.jpg", JPEG);
        let at = |path: &str| vault.root().join(path);
        symlink(&outside, at("Attachments/link.jpg")).unwrap();
        symlink(vault.0.join("elsewhere"), at("folder")).unwrap();
        symlink(at("Attachments/real.jpg"), at("Attachments/within.jpg")).unwrap();
        symlink(at(".trash/gone.jpg"), at("Attachments/trash.jpg")).unwrap();
        // The one that the note means decides, and not a deeper one.
        vault.put("Attachments/deeper/link.jpg", JPEG);

        let pictures = Pictures::default();
        for name in [
            "../private.jpg",
            "Attachments/../../private.jpg",
            outside.to_str().unwrap(),
            "link.jpg",
            "Attachments/link.jpg",
            "folder/far.jpg",
            "far.jpg",
            "gone.jpg",
            ".trash/gone.jpg",
            "trash.jpg",
        ] {
            assert_eq!(vault.find(&pictures, name), None, "{name}");
        }
        assert_eq!(
            vault.find(&pictures, "within.jpg").as_deref(),
            Some("Attachments/real.jpg")
        );
        assert!(
            pictures
                .path_of(&vault.0.join("no-vault"), "real.jpg")
                .is_err()
        );
    }

    #[test]
    fn only_pictures_are_read_and_their_bytes_say_which() {
        let vault = Vault::new("bytes");
        vault.put("a.jpg", JPEG);
        vault.put("really a png.jpg", PNG);
        vault.put("page.png", b"<html><script>alert(1)</script></html>");
        vault.put(
            "drawing.svg",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        );
        vault.put("note.md", b"# Note");
        vault.put("empty.jpg", b"");
        std::fs::create_dir_all(vault.root().join("folder.jpg")).unwrap();
        let mut large = JPEG.to_vec();
        large.resize(MAX_HOST_FILE_BYTES, 0);
        vault.put("largest.jpg", &large);
        large.push(0);
        vault.put("too large.jpg", &large);

        let pictures = Pictures::default();
        let mime = |name: &str| {
            let path = pictures.path_of(&vault.root(), name).ok()??;
            Some(load(&path).ok()??.mime)
        };
        assert_eq!(mime("a.jpg"), Some("image/jpeg"));
        assert_eq!(mime("really a png.jpg"), Some("image/png"));
        assert_eq!(mime("largest.jpg"), Some("image/jpeg"));
        for name in [
            "page.png",
            "drawing.svg",
            "note.md",
            "empty.jpg",
            "folder.jpg",
            "too large.jpg",
            "none.jpg",
        ] {
            assert_eq!(mime(name), None, "{name}");
        }
    }

    #[test]
    fn the_etag_is_that_of_the_contents() {
        let vault = Vault::new("etag");
        vault.put("a.jpg", JPEG);
        vault.put("copy.jpg", JPEG);
        let etag = |name: &str| load(&vault.root().join(name)).unwrap().unwrap().etag;
        let before = etag("a.jpg");
        assert_eq!(before, etag("copy.jpg"));
        vault.put("a.jpg", PNG);
        assert_ne!(before, etag("a.jpg"));
    }

    #[test]
    fn a_vault_that_changed_is_read_again_but_not_for_each_request() {
        let vault = Vault::new("changed");
        let old = vault.put("Attachments/a.jpg", JPEG);
        let pictures = Pictures::default();
        assert!(vault.find(&pictures, "a.jpg").is_some());

        // It was moved: the known path is gone, which is seen at once.
        std::fs::create_dir_all(vault.root().join("Pictures")).unwrap();
        std::fs::rename(old, vault.root().join("Pictures/a.jpg")).unwrap();
        assert_eq!(
            vault.find(&pictures, "a.jpg").as_deref(),
            Some("Pictures/a.jpg")
        );

        // A name that was not there is not looked for again right away.
        vault.put("Pictures/b.jpg", JPEG);
        assert_eq!(vault.find(&pictures, "b.jpg"), None);
        age(&pictures, READ_AGAIN);
        assert!(vault.find(&pictures, "b.jpg").is_some());

        std::fs::remove_file(vault.root().join("Pictures/b.jpg")).unwrap();
        assert_eq!(vault.find(&pictures, "b.jpg"), None);

        // Old names still serve, and are read again behind the reply.
        std::fs::create_dir_all(vault.root().join("P")).unwrap();
        vault.put("P/a.jpg", JPEG);
        age(&pictures, KEPT_FOR);
        assert!(pictures.is_old());
        let found = vault.find(&pictures, "a.jpg");
        assert_eq!(found.as_deref(), Some("Pictures/a.jpg"));
        pictures.read_again(&vault.root());
        assert!(!pictures.is_old());
        let found = vault.find(&pictures, "a.jpg");
        assert_eq!(found.as_deref(), Some("P/a.jpg"));
    }

    fn age(pictures: &Pictures, by: Duration) {
        let mut index = pictures.index.lock().unwrap();
        let index = Arc::get_mut(index.as_mut().unwrap()).unwrap();
        index.read_at = Instant::now().checked_sub(by).unwrap();
    }

    #[test]
    fn a_known_name_does_not_wait_while_the_vault_is_read() {
        let vault = Vault::new("waiting");
        vault.put("Attachments/a.jpg", JPEG);
        let pictures = Arc::new(Pictures::default());
        assert!(vault.find(&pictures, "a.jpg").is_some());
        age(&pictures, KEPT_FOR);

        let reading = pictures.reading.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let (root, theirs) = (vault.root(), Arc::clone(&pictures));
        let other = std::thread::spawn(move || {
            tx.send(theirs.path_of(&root, "a.jpg").unwrap().is_some())
                .unwrap();
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(true));
        drop(reading);
        other.join().unwrap();
    }

    #[test]
    fn a_vault_without_an_end_is_not_read_to_the_end() {
        let vault = Vault::new("limit");
        for name in ["a.jpg", "b.jpg", "c.jpg"] {
            vault.put(name, JPEG);
        }
        let known = |most| Index::of(vault.root(), most).by_name.len();
        assert_eq!((known(3), known(2)), (3, 2));
    }
}
