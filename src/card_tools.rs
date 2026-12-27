//! Music and lights: what a control of a card does with a program
//! (`random-album-of-the-day`, `openhue`) and without a turn.
//!
//! A [`Job`] is one of a few fixed things, and the command line for each is
//! written here. That is why a host node gets it as a request of its own and
//! not as `NodeRpc::Exec`: whoever sends one chooses an album or a room, never
//! a command. The daemon makes it from its own expansion of the card
//! ([`Job::of`]), and whoever runs it checks it again ([`Job::run`]), a host
//! node too, which cannot know where it was made.
//!
//! **Where.** The daemon does it itself if it has the program, else a desktop
//! does. Of several desktops the one that asked comes first, then the one used
//! last ([`NodeRegistry::desktops_for`]), a locked one too: it may be the only
//! one at home. Lights begin with the place that last did it. Music plays on
//! the Spotify player that is active, which need not be where the program runs.
//!
//! **Again elsewhere.** Every job sets something to a value that it names, so
//! after a failure the next place may try. Music is the exception once a place
//! did not answer in time: it may still start there, and would then start
//! twice. All places together have [`Limits::total`], and the next one gets
//! what is left of it. A node does not learn how much that is, so with music it
//! may go on after the server has stopped waiting.
//!
//! **In turn.** Jobs for lights run one after another ([`Lights`]), or a slow
//! "on" would end after the "off" that came later. So none may go on after the
//! server has stopped waiting for it, and a place is tried only if there is
//! time for all of it.
//!
//! **What went wrong.** The words of the programs are for a terminal, and
//! `openhue` ends with success whatever happens. [`Job::reason`] knows what
//! they say (`spotify_player` 0.26, `openhue` 0.26, read from their sources)
//! and gives a person the cause. Their own words are in the log at `debug`.
//!
//! **Tests.** The real programs would play music and switch the lights of
//! whoever runs them, so [`Tools::default`] names none. `Config::load` puts in
//! the real ones, and not under Cargo or with the scripted agent.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::protocol::{
    Actor, HostSummary, LightChange, NodeErrorCode, NodeExecAuth, NodeRpc, NodeRpcResult,
};
use crate::server::nodes::NodeRegistry;
use crate::store::Lane;
use crate::viewer_core::actions::run_command;
use crate::widget::{HostAction, HueWhat, InputValue, Values, WARMTH};

const MAX_NAME_CHARS: usize = 200;
const MAX_ROOMS: usize = 32;
const MAX_SAID_BYTES: usize = 4096;
/// What the bridge takes, from cool to warm.
const MIREK: std::ops::RangeInclusive<u32> = 153..=500;

#[derive(Debug, Clone, Copy)]
struct Limits {
    /// For one place, with all calls of the program that it takes.
    album: Duration,
    lights: Duration,
    /// How much longer the server waits for a node, which says itself that its
    /// time was up.
    reply: Duration,
    /// For all places, and for waiting until it is this job's turn.
    total: Duration,
    /// With less than this left, no further place is tried to play an album.
    least: Duration,
}

const LIMITS: Limits = Limits {
    // The program may first start a player (up to 14 s) and then the album
    // (up to 10 s).
    album: Duration::from_secs(25),
    lights: Duration::from_secs(8),
    reply: Duration::from_secs(2),
    // The desktop apps give up after 30 s (`viewer_core::stream`).
    total: Duration::from_secs(28),
    least: Duration::from_secs(5),
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// Start this Spotify album.
    PlayAlbum(String),
    SetLights(LightChange),
}

/// The programs, by name on `PATH` or by path. An empty name is none.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Tools {
    pub album: String,
    pub lights: String,
}

impl Tools {
    /// The real ones, unless this is a test.
    pub fn for_agent(command: &[String]) -> Self {
        // Cargo sets it for what it runs, and that hands it on.
        let under_cargo = std::env::var_os("CARGO_MANIFEST_DIR").is_some();
        Self::for_agent_under(command, under_cargo)
    }

    fn for_agent_under(command: &[String], cargo: bool) -> Self {
        let scripted = command.iter().any(|arg| arg == "mock-agent");
        if scripted || cargo {
            return Self::default();
        }
        Self {
            album: "random-album-of-the-day".to_string(),
            lights: "openhue".to_string(),
        }
    }

    pub fn can_play_album(&self) -> bool {
        is_installed(&self.album)
    }

    pub fn can_set_lights(&self) -> bool {
        is_installed(&self.lights)
    }
}

/// Why a place did not do it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// It may still happen.
    TimedOut,
    /// Why, as the end of a sentence for a person.
    Said(String),
}

impl Failure {
    pub fn into_result(self) -> NodeRpcResult {
        let (code, message) = match self {
            Self::TimedOut => (NodeErrorCode::Timeout, "it took too long".to_string()),
            Self::Said(message) => (NodeErrorCode::Failed, message),
        };
        NodeRpcResult::Error { code, message }
    }
}

impl Job {
    /// What the control `name` of a card does now that the inputs hold
    /// `values`, which `widget::check_values` has let through. `None` if it is
    /// no job for a program.
    pub fn of(action: &HostAction, name: &str, values: &Values) -> Option<Self> {
        let change = match action {
            HostAction::SpotifyPlay { album_id } => {
                return Some(Self::PlayAlbum(album_id.clone()));
            }
            HostAction::HueSet { room, what, .. } => {
                let room = room.clone();
                match (what, values.get(name)?) {
                    (HueWhat::Power, InputValue::Bool(on)) => LightChange::Power { room, on: *on },
                    (HueWhat::Level, InputValue::Int(percent)) => LightChange::Level {
                        room,
                        percent: u32::try_from(*percent).ok()?,
                    },
                    (HueWhat::Warmth, InputValue::Text(chosen)) => LightChange::Warmth {
                        room,
                        mirek: WARMTH.iter().find(|(value, ..)| value == chosen)?.2,
                    },
                    (HueWhat::Power | HueWhat::Level | HueWhat::Warmth, _) => return None,
                }
            }
            HostAction::HueScene { room } => match values.get(name)? {
                InputValue::Text(scene) => LightChange::Scene {
                    room: room.clone(),
                    scene: scene.clone(),
                },
                InputValue::Bool(_) | InputValue::Int(_) => return None,
            },
            HostAction::HueAllOff { rooms } => LightChange::Off {
                rooms: rooms.clone(),
            },
            HostAction::JournalTick { .. }
            | HostAction::JournalAdd { .. }
            | HostAction::TaskTick { .. }
            | HostAction::MemoryApprove { .. }
            | HostAction::PlanConfirm { .. }
            | HostAction::PlanDraft { .. } => return None,
        };
        Some(Self::SetLights(change))
    }

    /// Whether every argument is one that a card can have, and none of them
    /// can be read as an option by the program.
    pub fn check(&self) -> Result<(), String> {
        let ensure = |fine: bool, message: &str| fine.then_some(()).ok_or(message.to_string());
        let name = |name: &str| {
            ensure(
                !name.trim().is_empty()
                    && name.chars().count() <= MAX_NAME_CHARS
                    && !name.starts_with('-')
                    && !name.chars().any(char::is_control),
                "this is not the name of a room or a scene",
            )
        };
        match self {
            Self::PlayAlbum(id) => ensure(
                (15..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric()),
                "this is not the id of a Spotify album",
            ),
            Self::SetLights(change) => match change {
                LightChange::Power { room, on: _ } => name(room),
                LightChange::Level { room, percent } => {
                    name(room)?;
                    ensure(*percent <= 100, "a brightness is 0 to 100 percent")
                }
                LightChange::Warmth { room, mirek } => {
                    name(room)?;
                    ensure(
                        MIREK.contains(mirek),
                        "this color temperature is out of range",
                    )
                }
                LightChange::Scene { room, scene } => {
                    room.as_deref().map_or(Ok(()), name)?;
                    name(scene)
                }
                LightChange::Off { rooms } => {
                    ensure(
                        (1..=MAX_ROOMS).contains(&rooms.len()),
                        "this takes 1 to 32 rooms",
                    )?;
                    rooms.iter().try_for_each(|room| name(room))
                }
            },
        }
    }

    fn can_run(&self, tools: &Tools) -> bool {
        match self {
            Self::PlayAlbum(_) => tools.can_play_album(),
            Self::SetLights(_) => tools.can_set_lights(),
        }
    }

    fn rpc(&self) -> NodeRpc {
        match self.clone() {
            Self::PlayAlbum(album_id) => NodeRpc::PlayAlbum { album_id },
            Self::SetLights(change) => NodeRpc::SetLights { change },
        }
    }

    /// The program, and the arguments of each call of it in turn.
    fn calls<'a>(&self, tools: &'a Tools) -> (&'a str, Vec<Vec<String>>) {
        let line = |parts: &[&str]| parts.iter().map(|part| part.to_string()).collect();
        let change = match self {
            Self::PlayAlbum(id) => return (&tools.album, vec![line(&["--play-id", id])]),
            Self::SetLights(change) => change,
        };
        let calls = match change {
            LightChange::Power { room, on: true } => vec![line(&["set", "room", room, "--on"])],
            LightChange::Power { room, on: false } | LightChange::Level { room, percent: 0 } => {
                vec![line(&["set", "room", room, "--off"])]
            }
            LightChange::Level { room, percent } => {
                let percent = percent.to_string();
                vec![line(&[
                    "set",
                    "room",
                    room,
                    "--on",
                    "--brightness",
                    &percent,
                ])]
            }
            LightChange::Warmth { room, mirek } => {
                let mirek = mirek.to_string();
                vec![line(&["set", "room", room, "--on", "-t", &mirek])]
            }
            LightChange::Scene {
                room: Some(room),
                scene,
            } => vec![line(&["set", "scene", "--room", room, scene])],
            LightChange::Scene { room: None, scene } => vec![line(&["set", "scene", scene])],
            LightChange::Off { rooms } => rooms
                .iter()
                .map(|room| line(&["set", "room", room, "--off"]))
                .collect(),
        };
        (&tools.lights, calls)
    }

    fn limit(&self, limits: &Limits) -> Duration {
        match self {
            Self::PlayAlbum(_) => limits.album,
            Self::SetLights(_) => limits.lights,
        }
    }

    /// With less than this left, no further place is tried.
    fn least(&self, limits: &Limits) -> Duration {
        match self {
            Self::PlayAlbum(_) => limits.least,
            Self::SetLights(_) => limits.lights + limits.reply,
        }
    }

    /// Does it on this machine, and blocks for as long as one place has. Of
    /// several calls all are made while there is time, also after one that
    /// failed: the other rooms still go dark.
    pub fn run(&self, tools: &Tools) -> Result<(), Failure> {
        self.run_within(tools, self.limit(&LIMITS))
    }

    fn run_within(&self, tools: &Tools, timeout: Duration) -> Result<(), Failure> {
        self.check().map_err(Failure::Said)?;
        let until = Instant::now() + timeout;
        let (program, calls) = self.calls(tools);
        let mut failed = None;
        for args in calls {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Failure::TimedOut);
            }
            let said = match run_command(program, &args, left, MAX_SAID_BYTES) {
                Ok(end) => match self.reason(end.status.success(), &end.stdout, &end.stderr) {
                    None => continue,
                    Some(reason) => {
                        tracing::debug!("{program} failed: {} {}", end.stdout, end.stderr);
                        reason
                    }
                },
                Err(_) if Instant::now() >= until => return Err(Failure::TimedOut),
                Err(e) => {
                    tracing::debug!("cannot run {program}: {e:#}");
                    "its program does not start"
                }
            };
            failed.get_or_insert_with(|| Failure::Said(said.to_string()));
        }
        failed.map_or(Ok(()), Err)
    }
}

impl Job {
    /// Why the program did not do it, or `None` if it did.
    fn reason(&self, success: bool, stdout: &str, stderr: &str) -> Option<&'static str> {
        let said = format!("{stdout}\n{stderr}").to_lowercase();
        let says = |parts: &[&str]| parts.iter().any(|part| said.contains(part));
        match self {
            Self::PlayAlbum(_) if success => None,
            Self::PlayAlbum(_) => Some(
                if says(&[
                    "no cached credentials",
                    "authenticat",
                    "auth code",
                    "invalid_grant",
                    "token is not valid",
                    "status code 401",
                ]) {
                    "nobody is signed in to Spotify there"
                } else if says(&[
                    "no active spotify",
                    "no_active_device",
                    "no active device",
                    "status code 404",
                ]) {
                    "no Spotify player is open. Open Spotify and try again"
                } else if says(&["status code 403"]) {
                    "Spotify does not allow it for this account or player"
                } else if says(&["dns error", "error sending request", "connection refused"]) {
                    "Spotify cannot be reached from there"
                } else {
                    "its player reported a problem"
                },
            ),
            // It writes nothing there when all is well.
            Self::SetLights(_) if says(&["not configured yet"]) => {
                Some("no Hue bridge is set up there")
            }
            Self::SetLights(_) if success && stderr.trim().is_empty() => None,
            Self::SetLights(_) => Some(
                if says(&["no room(s) found", "not found", "has no grouped light"]) {
                    "the Hue bridge does not know this room or scene"
                } else if says(&[
                    "dial tcp",
                    "no route to host",
                    "timeout",
                    "deadline exceeded",
                ]) {
                    "the Hue bridge cannot be reached from there"
                } else {
                    "the Hue bridge reported a problem"
                },
            ),
        }
    }
}

/// The control of a card that a person used.
#[derive(Debug, Clone)]
pub struct Asked {
    /// The turn that shows the card.
    pub turn_id: u64,
    pub conversation_id: u64,
    /// The device that the request came from, or `None` for this machine.
    pub device_id: Option<String>,
}

/// What became of a job, with a sentence for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// The sentence is empty if there is nothing to say.
    Done(String),
    /// No machine can do it.
    Unavailable(String),
    Failed(String),
}

#[derive(Debug)]
enum Place {
    Here,
    Desktop(HostSummary),
}

impl Place {
    fn name(&self) -> &str {
        match self {
            Self::Here => "the server",
            Self::Desktop(host) => &host.name,
        }
    }

    fn device_id(&self) -> Option<&str> {
        match self {
            Self::Here => None,
            Self::Desktop(host) => Some(&host.device_id),
        }
    }

    /// Whether whoever asked sits there.
    fn is_where(&self, asked: &Asked) -> bool {
        match self {
            Self::Here => asked.device_id.is_none(),
            Self::Desktop(host) => asked.device_id.as_ref() == Some(&host.device_id),
        }
    }
}

/// Whoever holds it changes the lights. In it is the desktop that last did,
/// or `None` if that was this machine or nobody yet.
pub type Lights = tokio::sync::Mutex<Option<String>>;

/// Does `job` for a person who used the control of a card. The caller has
/// checked that this is what happened (`CallerTrust::may_use_cards`): a node
/// takes the request only in a person's name.
pub async fn carry_out(
    nodes: &Arc<NodeRegistry>,
    lights: &Lights,
    tools: &Tools,
    job: Job,
    asked: &Asked,
) -> Ended {
    carry_out_within(&LIMITS, nodes, lights, tools, job, asked).await
}

async fn carry_out_within(
    limits: &Limits,
    nodes: &Arc<NodeRegistry>,
    lights: &Lights,
    tools: &Tools,
    job: Job,
    asked: &Asked,
) -> Ended {
    let until = Instant::now() + limits.total;
    if let Err(message) = job.check() {
        return Ended::Failed(format!("Nothing was done: {message}."));
    }
    let mut last = match &job {
        Job::PlayAlbum(_) => None,
        Job::SetLights(_) => {
            let patience = limits.total.saturating_sub(job.least(limits));
            match tokio::time::timeout(patience, lights.lock()).await {
                Ok(last) => Some(last),
                Err(_) => {
                    return Ended::Failed(
                        "The lights are still busy with an earlier change. Nothing was changed."
                            .to_string(),
                    );
                }
            }
        }
    };
    let here = job.can_run(tools).then_some(Place::Here);
    let desktops = nodes
        .desktops_for(&job.rpc(), asked.device_id.as_deref())
        .into_iter()
        .map(Place::Desktop);
    let mut places: Vec<Place> = here.into_iter().chain(desktops).collect();
    if let Some(last) = last.as_ref().and_then(|last| last.as_deref()) {
        places.sort_by_key(|place| place.device_id() != Some(last));
    }
    let mut first_failure = None;
    for place in places {
        let left = until.saturating_duration_since(Instant::now());
        if first_failure.is_some() && left < job.least(limits) {
            break;
        }
        let limit = job.limit(limits);
        let tried = match &place {
            Place::Here => {
                let (job, tools) = (job.clone(), tools.clone());
                tokio::task::spawn_blocking(move || job.run_within(&tools, limit.min(left)))
                    .await
                    .unwrap_or_else(|_| Err(Failure::Said("it broke off".to_string())))
            }
            Place::Desktop(host) => {
                let wait = (limit + limits.reply).min(left);
                on_desktop(nodes, &job, host, asked, wait).await
            }
        };
        let failure = match tried {
            Ok(()) => {
                if let Some(last) = &mut last {
                    **last = place.device_id().map(String::from);
                }
                return Ended::Done(done(&job));
            }
            Err(failure) => failure,
        };
        let may_still_play = matches!(job, Job::PlayAlbum(_)) && failure == Failure::TimedOut;
        first_failure.get_or_insert_with(|| failed(&job, &place, asked, &failure));
        if may_still_play {
            return Ended::Failed(failed(&job, &place, asked, &failure));
        }
    }
    match (first_failure, &job) {
        (Some(message), _) => Ended::Failed(message),
        (None, Job::PlayAlbum(_)) => {
            Ended::Unavailable("No connected computer can play this on Spotify.".to_string())
        }
        (None, Job::SetLights(_)) => {
            Ended::Unavailable("No connected computer can control the lights.".to_string())
        }
    }
}

async fn on_desktop(
    nodes: &Arc<NodeRegistry>,
    job: &Job,
    host: &HostSummary,
    asked: &Asked,
    wait: Duration,
) -> Result<(), Failure> {
    let auth = NodeExecAuth {
        turn_id: asked.turn_id,
        conversation_id: asked.conversation_id,
        actor: Actor::Human,
        lane: Lane::Thread,
    };
    let answer = nodes
        .call_rpc(&host.device_id, job.rpc(), Some(&auth), wait)
        .await;
    match answer {
        Ok(NodeRpcResult::Ok) => Ok(()),
        // Without an answer nobody knows whether the request arrived.
        Ok(NodeRpcResult::Error {
            code: NodeErrorCode::Timeout,
            ..
        })
        | Err(NodeErrorCode::Timeout | NodeErrorCode::Offline) => Err(Failure::TimedOut),
        Ok(NodeRpcResult::Error { message, .. }) => Err(Failure::Said(one_line(&message))),
        Ok(_) => Err(Failure::Said("it sent an unusable answer".to_string())),
        Err(_) => Err(Failure::Said("it does not take this request".to_string())),
    }
}

/// Lights are seen to change. Music can start in another room, or on the phone,
/// and the program does not say where.
fn done(job: &Job) -> String {
    match job {
        Job::SetLights(_) => String::new(),
        Job::PlayAlbum(_) => "Playing on your active Spotify player.".to_string(),
    }
}

fn failed(job: &Job, place: &Place, asked: &Asked, failure: &Failure) -> String {
    let on = if place.is_where(asked) {
        String::new()
    } else {
        format!(" on {}", place.name())
    };
    match (job, failure) {
        (Job::PlayAlbum(_), Failure::TimedOut) => {
            // Without a login the player opens a browser there and waits.
            format!(
                "Spotify{on} did not answer in time. The album may still start. \
                 If not, check that Spotify is signed in there."
            )
        }
        (Job::PlayAlbum(_), Failure::Said(why)) => format!("Spotify{on} did not play this: {why}."),
        (Job::SetLights(_), Failure::TimedOut) => {
            "The lights did not answer in time. They may still change.".to_string()
        }
        (Job::SetLights(_), Failure::Said(why)) => format!("The lights did not change: {why}."),
    }
}

/// The first line that says something, short enough for a banner.
fn one_line(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty());
    line.unwrap_or("it failed")
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect()
}

/// Whether `program`, a path or a name on `PATH`, is an executable file.
pub(crate) fn is_installed(program: &str) -> bool {
    if program.is_empty() {
        return false;
    }
    use std::os::unix::fs::PermissionsExt;
    let executable = |path: &Path| {
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if program.contains('/') {
        return executable(Path::new(program));
    }
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| executable(&dir.join(program))))
}

#[cfg(test)]
mod tests;
