//! Asking Computer: a field, below it what the question is about.
//!
//! - **Enter always sends what is typed.** The question that a caller offers is a row only while
//!   the field is empty, but a row can still be there when somebody types fast, so its `pick`
//!   counts by its text.
//! - **The window closes when the question was taken.** Until then its text stays in the field, and
//!   the reason is above it if it was refused. If the window goes before, the question goes on, and
//!   only a failure is told.
//! - The field alone submits its text. With an offered question the page searches instead, as only
//!   then the menu hears when the field is empty again.
//! - **A question without an answer may have been asked.** The daemon can have it although it never
//!   said so, and asking again costs a second run, so that is said in other words than a refusal.
//! - **Files of the caller are copied before anything else** ([`Folder`]), because some callers
//!   delete them as soon as the window is open. What is typed meanwhile stays,
//!   as the window has the same page already, see `views` in `nix/menus.nix`.
//! - Without files, a question is about those that a file manager on the screen points at
//!   ([`context`]). The window does not wait for them, but a question does, for a moment.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::context::{self, Context, Folder, Places};
use super::daemon::Failure;
use super::shell::{Accent, FromShell, Icon, Input, Other, Row, Sender, Shell, View};
use super::text::{clean, fill, join, trunc};
use super::tools::Tools;
use super::{About, End, Menu};
use crate::attachments::{MAX_ATTACHMENTS, MAX_TOTAL_RAW_BYTES};
use crate::cli::Question;
use crate::copy;
use crate::protocol::{AgentState, AttachmentKind, InputSource, Status};

/// The row with the question of the caller.
const OFFER: &str = "offer";
/// How long a question waits for the files that it is about.
const PATIENCE: Duration = Duration::from_secs(2);
/// What takes longer turns the field's icon. Mostly nothing does, and that would only flicker.
const NOTICED: Duration = Duration::from_millis(150);
/// Until spoken answers are on or off.
const SPEAK_LIMIT: Duration = Duration::from_secs(5);
/// The line in the field.
const MAX_HINT: usize = 78;

/// `about` is what another menu gave; without it the arguments and variables of the caller count,
/// and the files that a file manager on the screen points at (`context`).
pub async fn run(
    tools: &Tools,
    shell: &mut Shell,
    parent: Option<&str>,
    about: Option<About>,
) -> End {
    let places = Places::here().ok();
    run_in(tools, shell, parent, about, places).await
}

async fn run_in(
    tools: &Tools,
    shell: &mut Shell,
    parent: Option<&str>,
    about: Option<About>,
    places: Option<Places>,
) -> End {
    let subject = match about {
        Some(about) => Subject::from(about),
        None => {
            let (tools, places) = (tools.clone(), places.clone());
            let taken = tokio::task::spawn_blocking(move || Subject::of_caller(&tools, places));
            taken.await.expect("copying files does not panic")
        }
    };
    let look = places.filter(|_| subject.alone);
    let (news, mut arriving) = mpsc::unbounded_channel();
    let mut page = Page {
        tools: tools.clone(),
        window: shell.sender(),
        news,
        parent: parent.map(str::to_string),
        subject,
        context: None,
        looking: look.is_some(),
        status: None,
        doing: Doing::Nothing,
        began: Instant::now(),
        late: false,
        empty: true,
    };
    page.draw();
    // Without rows the window would wait for some.
    page.window.done();
    page.offer();
    if let Some(problem) = page.subject.problem(false) {
        page.window.error(problem);
    }
    page.ask_status();

    // Not a task, so that its files go with this menu.
    let found = async {
        match &look {
            Some(places) => context::find(&tools.settings, places).await,
            None => None,
        }
    };
    tokio::pin!(found);
    let mut there = true;
    loop {
        let patience = match page.doing {
            Doing::Waiting(_, until) => Some(until),
            _ => None,
        };
        let noticed = (page.pending() && !page.late).then(|| page.began + NOTICED);
        let end = tokio::select! {
            event = shell.next(), if there => match event {
                None if page.idle() => Some(End::Closed),
                // What was asked goes on.
                None => { there = false; None }
                Some(FromShell::Back(_)) => page.idle().then_some(End::Back),
                Some(FromShell::Query(typed)) => { page.typed(&typed.text); None }
                Some(FromShell::Pick(pick)) => page.enter(&pick.query),
                Some(FromShell::Submit(typed)) => page.enter(&typed.text),
                Some(FromShell::Opened(_) | FromShell::Closed(_)) => None,
            },
            context = &mut found, if page.looking => {
                page.looking = false;
                page.context = context;
                page.draw();
                page.send_waiting();
                None
            }
            () = at(patience) => {
                page.send_waiting();
                None
            }
            () = at(noticed) => {
                page.late = true;
                page.draw();
                None
            }
            Some(news) = arriving.recv() => page.hear(news).await,
        };
        if let Some(end) = end {
            return end;
        }
    }
}

async fn at(time: Option<Instant>) {
    match time {
        Some(time) => tokio::time::sleep_until(time).await,
        None => std::future::pending().await,
    }
}

/// A question that the caller offers.
struct Offer {
    prompt: String,
    row: Row,
}

/// What the question is about, as the caller or another menu says.
#[derive(Default)]
struct Subject {
    reply_to: Option<u64>,
    interrupt: bool,
    project: Option<String>,
    files: Vec<PathBuf>,
    images: Vec<PathBuf>,
    /// The whole placeholder.
    placeholder: Option<String>,
    context: Option<String>,
    pose: Option<String>,
    offer: Option<Offer>,
    /// Why no question can be sent.
    unsendable: Option<String>,
    /// Why no reply can be sent. A new question can.
    unknown: Option<String>,
    /// Nothing was said that rules out the files on the screen.
    alone: bool,
    /// Has the copies of the files in it.
    _folder: Option<Folder>,
}

impl From<About> for Subject {
    fn from(about: About) -> Self {
        Self {
            reply_to: about.reply_to,
            interrupt: about.interrupt,
            project: about.project,
            context: about.context,
            ..Self::default()
        }
    }
}

impl Subject {
    /// Why a question cannot be sent. `new` is one that begins a conversation.
    fn problem(&self, new: bool) -> Option<&str> {
        let unknown = self.unknown.as_ref().filter(|_| !new);
        self.unsendable.as_ref().or(unknown).map(String::as_str)
    }

    /// Copies files.
    fn of_caller(tools: &Tools, places: Option<Places>) -> Self {
        let copy = &copy::shared().menus.ask;
        let line = |name: &str| {
            let line = tools.variable(name).map(clean);
            line.filter(|line| !line.is_empty())
        };
        let argument = tools.args.first().map(String::as_str);
        let reply = argument.filter(|id| !id.is_empty());
        let reply = reply.or(tools.variable("REPLY_TO"));
        let files = tools.variable("ATTACH_FILE").map(paths);
        let images = tools.variable("ATTACH_IMAGE").map(paths);
        let (files, images) = (files.unwrap_or_default(), images.unwrap_or_default());
        let mut subject = Self {
            interrupt: tools.variable("INTERRUPT") == Some("1"),
            project: line("PROJECT"),
            placeholder: line("PROMPT_PREFIX"),
            context: line("CONTEXT"),
            pose: line("POSE"),
            alone: reply.is_none() && files.is_empty() && images.is_empty(),
            offer: tools.variable("DEFAULT_PROMPT").map(|prompt| {
                let mut row = Row::new(
                    OFFER,
                    line("DEFAULT_LABEL").unwrap_or(copy.overview.clone()),
                );
                row.subtitle = line("DEFAULT_HINT");
                Offer {
                    prompt: prompt.to_string(),
                    row: row.icon("ask"),
                }
            }),
            ..Self::default()
        };
        if let Some(id) = reply {
            match id.trim().trim_start_matches('#').parse() {
                Ok(id) => subject.reply_to = Some(id),
                Err(_) => subject.unknown = Some(fill(&copy.no_conversation, "id", trunc(id, 24))),
            }
        }
        if files.len() + images.len() > MAX_ATTACHMENTS {
            subject.unsendable = Some(fill(&copy.too_many, "n", MAX_ATTACHMENTS));
        } else if !(files.is_empty() && images.is_empty())
            && let Err(problem) = subject.take(files, images, places)
        {
            subject.unsendable = Some(problem);
        }
        subject
    }

    fn take(
        &mut self,
        files: Vec<PathBuf>,
        images: Vec<PathBuf>,
        places: Option<Places>,
    ) -> Result<(), String> {
        let places = places.ok_or("There is no directory for the attachments")?;
        let folder = Folder::new(&places.runtime).map_err(|error| error.to_string())?;
        let all = files.iter().map(|path| (path, AttachmentKind::File));
        let all = all.chain(images.iter().map(|path| (path, AttachmentKind::Image)));
        let mut size = 0;
        for (number, (path, kind)) in all.enumerate() {
            let taken = folder.take(number, path, kind)?;
            size += std::fs::metadata(&taken).map_or(0, |meta| meta.len());
            match kind {
                AttachmentKind::File => &mut self.files,
                AttachmentKind::Image => &mut self.images,
            }
            .push(taken);
        }
        // The daemon would say it too, but only after the question was typed.
        if size > MAX_TOTAL_RAW_BYTES as u64 {
            let copy = &copy::shared().menus.ask;
            return Err(fill(&copy.too_large, "n", MAX_TOTAL_RAW_BYTES >> 20));
        }
        self._folder = Some(folder);
        Ok(())
    }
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

/// What Enter does with a text.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Typed {
    Speak,
    Distill,
    Memory,
    Question(Typing),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Typing {
    text: String,
    new: bool,
    profile: Option<&'static str>,
    nudge: bool,
}

/// A command is the whole text. Prefixes come in any order, and the last profile counts.
fn read(typed: &str) -> Typed {
    let mut text = typed.trim();
    match text {
        "/speak" | "/tts" => return Typed::Speak,
        "/distill" => return Typed::Distill,
        "/memory" | "/mem" => return Typed::Memory,
        _ => {}
    }
    let mut typing = Typing::default();
    loop {
        let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        match word {
            "!" | "/new" => typing.new = true,
            "/deep" | "/d" => typing.profile = Some("deep"),
            "/carbon" | "/c" => typing.profile = Some("carbon"),
            "/fast" => typing.profile = Some("fast"),
            // The word was "steer" until 2027, and hands keep it.
            "/nudge" | "!nudge" | "/steer" | "!steer" => typing.nudge = true,
            _ => break,
        }
        text = rest.trim_start();
    }
    typing.text = text.to_string();
    Typed::Question(typing)
}

enum Doing {
    Nothing,
    /// Not sent before the files on the screen are known, or it is too late for them.
    Waiting(Typing, Instant),
    Sending,
    Switching,
}

/// What arrives while the window is open, and after it.
enum News {
    Status(Result<Status, Failure>),
    Sent(Result<u64, Failure>),
    Switched(Result<(), String>),
}

struct Page {
    tools: Tools,
    window: Sender,
    news: mpsc::UnboundedSender<News>,
    parent: Option<String>,
    subject: Subject,
    context: Option<Context>,
    /// Whether the files on the screen are not known yet.
    looking: bool,
    status: Option<Result<Status, Failure>>,
    doing: Doing,
    /// Since when something is pending, and whether that is long enough to show it.
    began: Instant,
    late: bool,
    /// Whether nothing is typed.
    empty: bool,
}

impl Page {
    fn idle(&self) -> bool {
        matches!(self.doing, Doing::Nothing)
    }

    /// Whether an answer is still to come.
    fn pending(&self) -> bool {
        self.status.is_none() || self.looking || !self.idle()
    }

    fn begin(&mut self, doing: Doing) {
        if !self.pending() {
            (self.began, self.late) = (Instant::now(), false);
        }
        self.doing = doing;
        self.draw();
    }

    fn draw(&self) {
        self.window.view(self.view());
    }

    fn view(&self) -> View {
        let copy = copy::shared();
        let agent = self.agent();
        let sending = matches!(self.doing, Doing::Waiting(..) | Doing::Sending);
        let status = match agent {
            _ if sending => copy.menus.ask.sending.clone(),
            Some(AgentState::Down) => copy.status.offline.clone(),
            Some(AgentState::Locked) => copy.menus.ask.locked.clone(),
            Some(AgentState::Starting) => copy.menus.ask.starting.clone(),
            Some(AgentState::Ready) | None => self.count(&copy.menus.ask.active, |status| {
                // The queued ones are among them.
                status.active_threads.len()
            }),
        };
        let label = if self.subject.reply_to.is_some() {
            &copy.menus.row.reply
        } else {
            &copy.ask.action
        };
        let offers = self.subject.offer.is_some();
        View {
            parent: self.parent.clone(),
            input: if offers { Input::Query } else { Input::Text },
            accent: match agent {
                Some(AgentState::Down | AgentState::Locked) => Accent::Off,
                _ => Accent::Tertiary,
            },
            busy: self.pending() && self.late,
            hint: some(self.hint()),
            status: some(status),
            icon: Some(self.picture()),
            other: offers.then(|| Other {
                id: Menu::Ask.name().to_string(),
                label: label.clone(),
                ..Other::default()
            }),
            ..View::list(Menu::Ask.name(), &self.placeholder())
        }
    }

    fn placeholder(&self) -> String {
        let copy = copy::shared();
        let ask = &copy.menus.ask;
        if let Some(context) = &self.context {
            return context.placeholder.clone();
        }
        if let Some(placeholder) = &self.subject.placeholder {
            return placeholder.clone();
        }
        match (self.subject.reply_to, self.attachments()) {
            (Some(id), _) if self.subject.interrupt => fill(&ask.nudge, "id", id),
            (Some(id), _) => fill(&ask.reply, "id", id),
            (None, 0) => copy.ask.placeholder.clone(),
            (None, 1) => ask.about_one.clone(),
            (None, n) => fill(&ask.about_many, "n", n),
        }
    }

    /// What the question is about and what is worth knowing, then what the field understands if
    /// there is room for it. That is the only place that tells the prefixes.
    fn hint(&self) -> String {
        let copy = copy::shared();
        let ask = &copy.menus.ask;
        let down = self.agent() == Some(AgentState::Down);
        let trouble = match &self.status {
            Some(Err(failure)) if down => failure.to_string(),
            Some(Ok(_)) if down => copy.fail.agent_down.clone(),
            _ => String::new(),
        };
        let project = self.subject.project.as_ref();
        let speaks = matches!(&self.status, Some(Ok(status)) if status.speak);
        let context = join([
            trouble,
            self.subject.context.clone().unwrap_or_default(),
            project.map_or(String::new(), |slug| fill(&ask.project, "slug", slug)),
            match &self.status {
                Some(Ok(status)) => copy.list.waiting(status.needs_attention_count),
                _ => String::new(),
            },
            if speaks {
                ask.spoken.clone()
            } else {
                String::new()
            },
        ]);
        let commands = match self.subject.reply_to {
            _ if down => "",
            Some(_) => &ask.commands_reply,
            None => &ask.commands,
        };
        let length = context.chars().count();
        if length > MAX_HINT {
            return trunc(&context, MAX_HINT - 1);
        }
        if length + commands.chars().count() > MAX_HINT {
            return context;
        }
        join([context.as_str(), commands])
    }

    fn picture(&self) -> Icon {
        let subject = &self.subject;
        let pose = match (self.agent(), &subject.pose, subject.reply_to) {
            (Some(AgentState::Down), ..) => "sleepy",
            (Some(AgentState::Locked), ..) => "with-shield",
            (_, Some(pose), _) => pose,
            (_, None, Some(_)) if subject.interrupt => "sending",
            (_, None, Some(_)) => "with-microphone",
            _ if subject.project.is_some() || self.attachments() > 0 => "with-notebook",
            _ => "default",
        };
        let poses = &self.tools.settings.poses;
        let picture = poses.get(pose).or_else(|| poses.get("default"));
        picture.map_or_else(|| Icon::named("ask"), Icon::picture)
    }

    /// `None` as long as nobody knows.
    fn agent(&self) -> Option<AgentState> {
        Some(match self.status.as_ref()? {
            Ok(status) => status.agent,
            Err(Failure::Locked) => AgentState::Locked,
            Err(_) => AgentState::Down,
        })
    }

    /// Nothing for none.
    fn count(&self, template: &str, count: impl Fn(&Status) -> usize) -> String {
        match &self.status {
            Some(Ok(status)) if count(status) > 0 => fill(template, "n", count(status)),
            _ => String::new(),
        }
    }

    fn files(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        match &self.context {
            Some(context) => (context.files.clone(), context.images.clone()),
            None => (self.subject.files.clone(), self.subject.images.clone()),
        }
    }

    fn attachments(&self) -> usize {
        let (files, images) = self.files();
        files.len() + images.len()
    }

    fn typed(&mut self, text: &str) {
        if text.is_empty() != self.empty {
            self.empty = text.is_empty();
            self.offer();
        }
    }

    fn offer(&self) {
        if let Some(offer) = &self.subject.offer {
            let row = self.empty.then(|| offer.row.clone());
            self.window.set(row.into_iter().collect());
        }
    }

    fn ask_status(&self) {
        let (daemon, news) = (self.tools.daemon.clone(), self.news.clone());
        tokio::spawn(async move { news.send(News::Status(daemon.status().await)) });
    }

    /// Enter, with what is in the field.
    fn enter(&mut self, text: &str) -> Option<End> {
        if !self.idle() {
            return None;
        }
        let mut typing = match read(text) {
            Typed::Speak => {
                self.switch_speech();
                return None;
            }
            Typed::Distill => return self.open(&["distill"], true),
            Typed::Memory => return self.open(&["view", "--memory"], false),
            Typed::Question(typing) => typing,
        };
        if typing.text.is_empty() {
            match &self.subject.offer {
                Some(offer) => typing.text = offer.prompt.clone(),
                None if text.trim().is_empty() => {
                    self.window.close();
                    return Some(End::Closed);
                }
                // The question is still to come.
                None => return None,
            }
        }
        if let Some(problem) = self.subject.problem(typing.new) {
            self.window.error(problem);
            return None;
        }
        if self.looking {
            self.begin(Doing::Waiting(typing, Instant::now() + PATIENCE));
        } else {
            self.send(typing);
        }
        None
    }

    fn open(&self, args: &[&str], changes: bool) -> Option<End> {
        self.tools.open(&self.window, args);
        // Else it said why not.
        let started = !self.window.is_open();
        if started && changes {
            self.tools.wake();
        }
        started.then_some(End::Closed)
    }

    /// As the command line does it, which also works while Computer does not run.
    fn switch_speech(&mut self) {
        self.begin(Doing::Switching);
        let mut command = Command::new(self.tools.settings.program());
        if let Some(config) = &self.tools.settings.config {
            command.arg("--config").arg(config);
        }
        command
            .args(["speak", "toggle"])
            .stdin(Stdio::null())
            .kill_on_drop(true);
        let news = self.news.clone();
        tokio::spawn(async move {
            let done = match tokio::time::timeout(SPEAK_LIMIT, command.output()).await {
                Err(_) => Err(Failure::Unanswered.to_string()),
                Ok(Err(error)) => Err(error.to_string()),
                Ok(Ok(output)) if output.status.success() => Ok(()),
                Ok(Ok(output)) => {
                    let said = String::from_utf8_lossy(&output.stderr);
                    let line = said.lines().rfind(|line| !line.trim().is_empty());
                    Err(line.map_or_else(|| output.status.to_string(), clean))
                }
            };
            news.send(News::Switched(done))
        });
    }

    fn send_waiting(&mut self) {
        if let Doing::Waiting(typing, _) = &self.doing {
            self.send(typing.clone());
        }
    }

    fn send(&mut self, typing: Typing) {
        let (files, images) = self.files();
        let reply_to = self.subject.reply_to.filter(|_| !typing.new);
        let question = Question {
            // Files without a conversation begin one.
            new: typing.new || (reply_to.is_none() && !(files.is_empty() && images.is_empty())),
            interrupt: reply_to.is_some() && (typing.nudge || self.subject.interrupt),
            text: typing.text,
            profile: typing.profile.map(str::to_string),
            source: InputSource::Typed,
            project: self.subject.project.clone(),
            reply_to,
            files,
            images,
            ..Question::default()
        };
        self.begin(Doing::Sending);
        let (daemon, news) = (self.tools.daemon.clone(), self.news.clone());
        tokio::spawn(async move { news.send(News::Sent(daemon.ask(question).await)) });
    }

    async fn hear(&mut self, news: News) -> Option<End> {
        match news {
            News::Status(status) => {
                self.status = Some(status);
                self.draw();
                return None;
            }
            News::Sent(Ok(_)) | News::Switched(Ok(())) => {
                self.tools.wake();
                self.window.close();
                return Some(End::Closed);
            }
            News::Sent(Err(failure)) => {
                self.settle_down();
                self.refused(failure).await;
                // It may have gone just now.
                self.ask_status();
            }
            News::Switched(Err(why)) => {
                self.settle_down();
                let what = &copy::shared().menus.ask.speech_not_switched;
                self.tools.report(&self.window, what, &why).await;
            }
        }
        (!self.window.is_open()).then_some(End::Closed)
    }

    /// Says why a question was not taken, or that nobody knows whether it was.
    async fn refused(&self, failure: Failure) {
        let failure = match failure {
            Failure::Said(words) => Failure::Said(self.shorter(words)),
            Failure::Unsure => {
                let what = &copy::shared().menus.failure.unanswered;
                let why = failure.to_string();
                return self.tools.report(&self.window, what, &why).await;
            }
            other => other,
        };
        self.tools.fail(&self.window, &failure).await;
    }

    /// Files by their names. Where the copies are is nothing that anybody chose.
    fn shorter(&self, mut words: String) -> String {
        let (files, images) = self.files();
        for path in files.iter().chain(&images) {
            if let Some(name) = path.file_name() {
                words = words.replace(&*path.to_string_lossy(), &name.to_string_lossy());
            }
        }
        words
    }

    /// The text is still in the field.
    fn settle_down(&mut self) {
        self.doing = Doing::Nothing;
        self.draw();
    }
}

fn some(text: String) -> Option<String> {
    Some(text).filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::super::test::{Bench, FakeDaemon, Shown, Window, made_up};
    use super::super::{Page as Opened, context::test as desktop, settings::Settings};
    use super::*;
    use crate::protocol::{FailReason, Reply, Request};

    fn poses(bench: &Bench) -> Settings {
        let names = [
            "default",
            "with-notebook",
            "with-headphones",
            "with-microphone",
            "sending",
            "sleepy",
            "with-shield",
        ];
        Settings {
            poses: names
                .map(|name| (name.to_string(), format!("/poses/{name}.png").into()))
                .into(),
            ..bench.settings()
        }
    }

    fn pose(page: &Shown) -> &str {
        let path = page.view.icon.as_ref().unwrap().path.as_ref().unwrap();
        path.file_stem().unwrap().to_str().unwrap()
    }

    /// Of a question that the daemon may have.
    const UNSURE: &str = "Computer did not answer: Connection lost. Your message may have arrived.";

    /// The made up daemon has one active conversation.
    fn known(page: &Shown) -> bool {
        page.view.status.is_some()
    }

    /// A question as the daemon got it.
    #[derive(Debug, Default, PartialEq)]
    struct Asked {
        text: String,
        new: bool,
        profile: Option<String>,
        reply_to: Option<u64>,
        interrupt: bool,
        project: Option<String>,
        attached: Vec<PathBuf>,
    }

    fn asked(daemon: &FakeDaemon) -> Vec<Asked> {
        let asked = daemon.asked().into_iter().map(|request| match request {
            Request::Ask {
                text,
                new,
                profile,
                reply_to,
                interrupt,
                project,
                attachments,
                wait,
                automated,
                source,
                ..
            } => {
                assert!(!wait && !automated && source == InputSource::Typed);
                let attached = attachments.into_iter().map(|a| a.path).collect();
                Asked {
                    text,
                    new,
                    profile,
                    reply_to,
                    interrupt,
                    project,
                    attached,
                }
            }
            other => panic!("{other:?}"),
        });
        asked.collect()
    }

    fn question(text: &str) -> Asked {
        Asked {
            text: text.to_string(),
            ..Asked::default()
        }
    }

    /// The menu with the made up desktop of `context`.
    fn open_on(tools: &Tools, places: Places, bench: &Bench) -> Window {
        let (mut shell, window) = bench.window();
        let tools = tools.clone();
        tokio::spawn(async move {
            run_in(&tools, &mut shell, None, None, Some(places)).await;
            shell.close();
            shell.finish().await;
        });
        window
    }

    #[test]
    fn prefixes_come_in_any_order() {
        let typing = |text: &str, new, profile, nudge| {
            let text = text.to_string();
            Typed::Question(Typing {
                text,
                new,
                profile,
                nudge,
            })
        };
        for (typed, wanted) in [
            (
                "  And with rye? ",
                typing("And with rye?", false, None, false),
            ),
            ("! x", typing("x", true, None, false)),
            ("/new  x  y ", typing("x  y", true, None, false)),
            ("/deep x", typing("x", false, Some("deep"), false)),
            ("/d x", typing("x", false, Some("deep"), false)),
            ("/carbon x", typing("x", false, Some("carbon"), false)),
            ("/c x", typing("x", false, Some("carbon"), false)),
            ("/fast x", typing("x", false, Some("fast"), false)),
            ("/nudge x", typing("x", false, None, true)),
            ("!nudge x", typing("x", false, None, true)),
            ("/steer x", typing("x", false, None, true)),
            ("!steer x", typing("x", false, None, true)),
            // Each kind once, the last profile
            (
                "/new ! /deep /nudge /fast x",
                typing("x", true, Some("fast"), true),
            ),
            // Nothing to ask
            ("/deep", typing("", false, Some("deep"), false)),
            ("/new /c ", typing("", true, Some("carbon"), false)),
            ("", typing("", false, None, false)),
            // None of ours
            ("!x", typing("!x", false, None, false)),
            ("/Deep x", typing("/Deep x", false, None, false)),
            ("x /deep", typing("x /deep", false, None, false)),
            ("/speak louder", typing("/speak louder", false, None, false)),
            ("/deep /speak", typing("/speak", false, Some("deep"), false)),
            ("/speak", Typed::Speak),
            (" /tts ", Typed::Speak),
            ("/distill", Typed::Distill),
            ("/memory", Typed::Memory),
            ("/mem", Typed::Memory),
        ] {
            assert_eq!(read(typed), wanted, "{typed}");
        }
    }

    #[test]
    fn a_list_of_paths_has_lines_or_colons() {
        let list = |text: &str| -> Vec<String> {
            paths(text)
                .into_iter()
                .map(|path| path.display().to_string())
                .collect()
        };
        assert_eq!(list("/a: /b c ::/d"), ["/a", "/b c", "/d"]);
        assert_eq!(list("/a:b\n"), ["/a:b"]);
        assert_eq!(list(" /a \n\n /b:c"), ["/a", "/b:c"]);
        assert!(list(" \n ").is_empty());
    }

    #[tokio::test]
    async fn a_question_is_asked_and_the_window_closes() {
        let bench = Bench::new("ask-plain");
        let daemon = FakeDaemon::start(&bench);
        let tools = bench.tools_with(&daemon, poses(&bench), vec![], []);
        let mut window = bench.open(Opened::Ask(None), &tools);
        window.until(|page| page.view.id == "ask").await;
        let page = window.until(known).await;
        assert_eq!(page.view.placeholder.as_deref(), Some("Ask Computer…"));
        assert_eq!(page.view.input, Input::Text);
        assert_eq!(page.view.other, None, "nothing below the field");
        assert_eq!(page.view.accent, Accent::Tertiary);
        // The one that waits is no other one
        assert_eq!(page.view.status.as_deref(), Some("1 active"));
        assert_eq!(
            page.view.hint.as_deref(),
            Some(
                "1 needs your input · Spoken answers on · /deep · /fast · /carbon · /new · /speak"
            )
        );
        assert_eq!(pose(page), "default");
        assert!(page.rows.is_empty() && page.error.is_none());

        window.submit("/fast Is it raining? ").await;
        assert!(window.closed().await);
        tools.settle().await;
        let profile = Some("fast".to_string());
        assert_eq!(
            asked(&daemon),
            [Asked {
                profile,
                ..question("Is it raining?")
            }]
        );
        assert_eq!(bench.calls("wake"), ["now"]);
        assert!(bench.calls("notify").is_empty());
    }

    #[tokio::test]
    async fn an_empty_field_asks_nothing() {
        let bench = Bench::new("ask-empty");
        let daemon = FakeDaemon::start(&bench);
        let mut window = bench.open(Opened::Ask(None), &bench.tools(&daemon));
        window.until(|page| !page.view.id.is_empty()).await;
        window.submit(" ").await;
        assert!(window.closed().await);
        assert!(daemon.asked().is_empty());
    }

    #[tokio::test]
    async fn only_what_takes_long_is_busy() {
        let bench = Bench::new("ask-busy");
        let mut daemon = FakeDaemon::start(&bench);
        daemon.limit = Duration::from_millis(400);
        daemon.hang();
        let started = Instant::now();
        let mut window = bench.open(Opened::Ask(None), &bench.tools(&daemon));
        // The window is there before anything is known
        window.until(|page| page.done).await;
        assert!(!window.page.view.busy);
        window.until(|page| page.view.busy).await;
        assert!(started.elapsed() >= NOTICED);
        window.until(|page| !page.view.busy).await;
        assert_eq!(window.page.view.status.as_deref(), Some("Offline"));
        window.cancel().await;
    }

    #[tokio::test]
    async fn a_question_that_was_refused_stays() {
        let bench = Bench::new("ask-refused");
        let daemon = FakeDaemon::start(&bench);
        let tools = bench.tools(&daemon);
        daemon.answer(|request| match request {
            Request::Ask { .. } => Some(Reply::Error {
                message: "too many threads queued (limit 3)".to_string(),
            }),
            _ => None,
        });
        let mut window = bench.open(Opened::Ask(None), &tools);
        window.until(known).await;
        window.submit("Is it raining?").await;
        window
            .until(|page| page.view.status.as_deref() == Some("Sending…"))
            .await;
        assert_eq!(window.error().await, "too many threads queued (limit 3)");
        assert!(!window.page.view.busy);
        assert_eq!(window.page.view.status.as_deref(), Some("1 active"));
        // What is typed is only replaced by a view that says so
        assert_eq!(window.page.view.query, None);
        assert!(bench.calls("wake").is_empty());

        daemon.answer(|_| None);
        window.submit("Is it raining?").await;
        assert!(window.closed().await);
        assert_eq!(asked(&daemon).len(), 2);
        assert!(bench.calls("notify").is_empty(), "it was all in the window");
    }

    #[tokio::test]
    async fn only_one_question_at_a_time() {
        let bench = Bench::new("ask-twice");
        let mut daemon = FakeDaemon::start(&bench);
        daemon.limit = Duration::from_millis(100);
        let tools = bench.tools(&daemon);
        let mut window = bench.open(Opened::Ask(None), &tools);
        window.until(known).await;
        daemon.hang();
        for _ in 0..3 {
            window.submit("Is it raining?").await;
        }
        assert_eq!(window.error().await, UNSURE);
        assert_eq!(asked(&daemon).len(), 1);
        // The status is asked again, as it may have changed
        let offline = |page: &Shown| page.view.status.as_deref() == Some("Offline");
        window.until(offline).await;
        assert_eq!(window.page.error.as_deref(), Some(UNSURE));
    }

    #[tokio::test]
    async fn the_connection_can_go_after_the_question_went() {
        let bench = Bench::new("ask-lost");
        let daemon = FakeDaemon::start(&bench);
        daemon.answer(|request| match request {
            Request::Ask { .. } => Some(Reply::Error {
                message: crate::node::LOST_IN_FLIGHT.to_string(),
            }),
            _ => None,
        });
        let mut window = bench.open(Opened::Ask(None), &bench.tools(&daemon));
        window.until(known).await;
        window.submit("Is it raining?").await;
        assert_eq!(window.error().await, UNSURE);
        window.cancel().await;
    }

    #[tokio::test]
    async fn what_is_typed_before_the_page_is_there_counts() {
        let bench = Bench::new("ask-early");
        let daemon = FakeDaemon::start(&bench);
        let offer = ("HEY_COMPUTER_DEFAULT_PROMPT", "What is it?");
        for variables in [[("", "")], [offer]] {
            let tools = bench.tools_with(&daemon, bench.settings(), vec![], variables);
            let (mut shell, mut window) = bench.window();
            // The registered page is a plain field, which submits
            window.submit("Is it raining?").await;
            assert_eq!(run(&tools, &mut shell, None, None).await, End::Closed);
            assert_eq!(asked(&daemon).pop(), Some(question("Is it raining?")));
        }
        assert_eq!(asked(&daemon).len(), 2);
    }

    #[tokio::test]
    async fn a_question_goes_on_without_its_window() {
        let bench = Bench::new("ask-escape");
        let mut daemon = FakeDaemon::start(&bench);
        daemon.limit = Duration::from_millis(200);
        let tools = bench.tools(&daemon);
        let mut window = bench.open(Opened::Ask(None), &tools);
        window.until(known).await;
        daemon.hang();
        window.submit("Is it raining?").await;
        window
            .until(|page| page.view.status.as_deref() == Some("Sending…"))
            .await;
        window.cancel().await;
        assert!(!window.closed().await);
        let said = bench.calls("notify").join("\n");
        assert!(said.contains("Computer did not answer"), "{said}");
        assert!(said.contains("Your message may have arrived"), "{said}");
        assert!(!said.contains("did not take"), "{said}");
        assert_eq!(asked(&daemon).len(), 1);
    }

    #[tokio::test]
    async fn the_caller_says_what_it_is_about() {
        let bench = Bench::new("ask-caller");
        let daemon = FakeDaemon::start(&bench);
        let quiet = |_: &Request| None;
        type Variables = [(&'static str, &'static str); 4];
        const NONE: (&str, &str) = ("", "");
        let reply = ("HEY_COMPUTER_REPLY_TO", "41");
        let nudge = ("HEY_COMPUTER_INTERRUPT", "1");
        let project = ("HEY_COMPUTER_PROJECT", "garden");
        let headphones = ("HEY_COMPUTER_POSE", "with-headphones");
        let cases: Vec<(&str, Variables, &str, &str, &str, Asked)> = vec![
            (
                "",
                [reply, NONE, NONE, NONE],
                "Reply to #41…",
                "with-microphone",
                "/nudge",
                Asked {
                    reply_to: Some(41),
                    ..question("x")
                },
            ),
            // The argument is a newer wish than a variable
            (
                "7",
                [reply, NONE, NONE, NONE],
                "Reply to #7…",
                "with-microphone",
                "/nudge",
                Asked {
                    reply_to: Some(7),
                    ..question("x")
                },
            ),
            (
                "",
                [reply, nudge, NONE, NONE],
                "Nudge #41…",
                "sending",
                "/nudge",
                Asked {
                    reply_to: Some(41),
                    interrupt: true,
                    ..question("x")
                },
            ),
            (
                "",
                [reply, ("HEY_COMPUTER_INTERRUPT", "yes"), headphones, NONE],
                "Reply to #41…",
                "with-headphones",
                "/nudge",
                Asked {
                    reply_to: Some(41),
                    ..question("x")
                },
            ),
            // Without a conversation there is nothing to interrupt
            (
                "",
                [nudge, project, NONE, NONE],
                "Ask Computer…",
                "with-notebook",
                "Project: garden",
                Asked {
                    project: Some("garden".into()),
                    ..question("x")
                },
            ),
            (
                "",
                [
                    ("HEY_COMPUTER_PROMPT_PREFIX", "Details for #41…"),
                    reply,
                    project,
                    ("HEY_COMPUTER_CONTEXT", "Plan the\ngarden"),
                ],
                "Details for #41…",
                "with-microphone",
                "Plan the garden · Project: garden",
                Asked {
                    reply_to: Some(41),
                    project: Some("garden".into()),
                    ..question("x")
                },
            ),
        ];
        for (argument, variables, placeholder, picture, hint, wanted) in cases {
            daemon.answer(quiet);
            let args = Some(argument.to_string()).filter(|a| !a.is_empty());
            let tools = bench.tools_with(
                &daemon,
                poses(&bench),
                args.into_iter().collect(),
                variables,
            );
            let before = daemon.asked().len();
            let mut window = bench.open(Opened::Ask(None), &tools);
            let page = window.until(known).await;
            assert_eq!(page.view.placeholder.as_deref(), Some(placeholder));
            assert_eq!(pose(page), picture, "{placeholder}");
            let said = page.view.hint.clone().unwrap();
            assert!(said.contains(hint), "{said}");
            window.submit("x").await;
            assert!(window.closed().await);
            assert_eq!(asked(&daemon)[before..], [wanted]);
        }
    }

    #[tokio::test]
    async fn a_reply_can_begin_anew_or_interrupt() {
        let bench = Bench::new("ask-reply");
        let daemon = FakeDaemon::start(&bench);
        for (typed, wanted) in [
            (
                "/nudge x",
                Asked {
                    reply_to: Some(41),
                    interrupt: true,
                    ..question("x")
                },
            ),
            (
                "/nudge /new x",
                Asked {
                    new: true,
                    ..question("x")
                },
            ),
        ] {
            let tools = bench.tools_with(&daemon, bench.settings(), vec!["#41".into()], []);
            let before = daemon.asked().len();
            let mut window = bench.open(Opened::Ask(None), &tools);
            window.until(|page| !page.view.id.is_empty()).await;
            window.submit(typed).await;
            assert!(window.closed().await);
            assert_eq!(asked(&daemon)[before..], [wanted]);
        }
    }

    #[tokio::test]
    async fn a_question_of_the_caller_is_a_row_while_nothing_is_typed() {
        let bench = Bench::new("ask-offer");
        let daemon = FakeDaemon::start(&bench);
        let open = |label: &'static str| {
            let tools = bench.tools_with(
                &daemon,
                poses(&bench),
                vec![],
                [
                    (
                        "HEY_COMPUTER_DEFAULT_PROMPT",
                        "What is it?\nSay it in two lines.",
                    ),
                    ("HEY_COMPUTER_DEFAULT_LABEL", label),
                    ("HEY_COMPUTER_DEFAULT_HINT", "Name and year"),
                    ("HEY_COMPUTER_CONTEXT", "A song — somebody"),
                ],
            );
            bench.open(Opened::Ask(None), &tools)
        };
        let prompt = "What is it?\nSay it in two lines.";
        let last = || asked(&daemon).pop().unwrap();

        let mut window = open("");
        let page = window.until(|page| !page.rows.is_empty()).await;
        assert_eq!(page.view.input, Input::Query);
        assert_eq!(page.row(OFFER).title, "Overview");
        assert_eq!(page.row(OFFER).subtitle.as_deref(), Some("Name and year"));
        window.query("W").await;
        window.until(|page| page.rows.is_empty()).await;
        window.query("").await;
        window.until(|page| !page.rows.is_empty()).await;
        window.pick(OFFER, "open").await;
        assert!(window.closed().await);
        assert_eq!(last(), question(prompt));

        // The row is still there when somebody is fast
        let mut window = open("About it");
        window.until(|page| !page.rows.is_empty()).await;
        assert_eq!(window.page.row(OFFER).title, "About it");
        window.act(OFFER, "open", "Who sings?").await;
        assert!(window.closed().await);
        assert_eq!(last(), question("Who sings?"));

        // Only a prefix, or nothing
        let mut window = open("");
        window.until(|page| !page.rows.is_empty()).await;
        window.act("", "ask", " /deep ").await;
        assert!(window.closed().await);
        assert_eq!(
            last(),
            Asked {
                profile: Some("deep".into()),
                ..question(prompt)
            }
        );
    }

    #[tokio::test]
    async fn a_prefix_alone_is_no_question() {
        let bench = Bench::new("ask-prefix");
        let daemon = FakeDaemon::start(&bench);
        let mut window = bench.open(Opened::Ask(None), &bench.tools(&daemon));
        window.until(|page| !page.view.id.is_empty()).await;
        for typed in ["/deep", "/new ", "x"] {
            window.submit(typed).await;
        }
        assert!(window.closed().await);
        assert_eq!(asked(&daemon), [question("x")]);
    }

    #[tokio::test]
    async fn files_of_the_caller_are_there_until_they_were_read() {
        let bench = Bench::new("ask-files");
        let daemon = FakeDaemon::start(&bench);
        // The daemon reads them before it takes the question.
        daemon.answer(|request| match request {
            Request::Ask { attachments, .. } => {
                let read = attachments.iter().map(|a| std::fs::read(&a.path).unwrap());
                assert_eq!(read.collect::<Vec<_>>(), [b"a song", desktop::PNG]);
                None
            }
            _ => None,
        });
        let (song, picture) = (
            bench.dir().join("now:playing.md"),
            bench.dir().join("a.png"),
        );
        std::fs::write(&song, "a song").unwrap();
        std::fs::write(&picture, desktop::PNG).unwrap();
        let list = |path: &PathBuf| format!("{}\n", path.display());
        let tools = bench.tools_with(
            &daemon,
            poses(&bench),
            vec![],
            [
                ("HEY_COMPUTER_ATTACH_FILE", list(&song).as_str()),
                ("HEY_COMPUTER_ATTACH_IMAGE", list(&picture).as_str()),
            ],
        );
        let mut window = bench.open(Opened::Ask(None), &tools);
        let page = window.until(|page| !page.view.id.is_empty()).await;
        assert_eq!(
            page.view.placeholder.as_deref(),
            Some("Ask Computer about 2 attachments…")
        );
        assert_eq!(pose(page), "with-notebook");
        // As a script does whose window is open
        std::fs::remove_file(&song).unwrap();
        std::fs::remove_file(&picture).unwrap();
        window.submit("x").await;
        assert!(window.closed().await);
        let asked = asked(&daemon).pop().unwrap();
        assert!(asked.new && asked.reply_to.is_none());
        let [first, second] = asked.attached.as_slice() else {
            panic!("{asked:?}")
        };
        assert!(first.ends_with("now:playing.md") && second.ends_with("a.png"));
        assert!(!first.exists() && !second.exists(), "the copies are gone");
    }

    #[tokio::test]
    async fn what_cannot_be_sent_is_said_at_once() {
        let bench = Bench::new("ask-problems");
        let daemon = FakeDaemon::start(&bench);
        let file = |name: &str, start: &[u8], size: u64| {
            let path = bench.dir().join(name);
            std::fs::write(&path, start).unwrap();
            let file = std::fs::OpenOptions::new().write(true).open(&path);
            file.unwrap().set_len(size).unwrap();
            format!("{}\n", path.display())
        };
        let large = (0..3).map(|i| file(&format!("{i}.png"), desktop::PNG, 6 << 20));
        let large: String = large.collect();
        let many: String = (0..9).map(|i| file(&format!("{i}.md"), b"x", 1)).collect();
        let gone = bench.dir().join("gone.md").display().to_string();
        let file_name = "HEY_COMPUTER_ATTACH_FILE";
        for (name, value, problem) in [
            (
                "HEY_COMPUTER_ATTACH_IMAGE",
                large.as_str(),
                "The attachments are larger than 16 MiB in all",
            ),
            (file_name, many.as_str(), "More than 8 attachments"),
            (file_name, gone.as_str(), "gone.md is not there any more"),
            (
                file_name,
                file("long.md", b"x", (512 << 10) + 1).as_str(),
                "long.md: larger than 512 KiB",
            ),
            (
                "HEY_COMPUTER_ATTACH_IMAGE",
                file("photo.heic", b"\0\0\0\x18ftypheic", 12).as_str(),
                "photo.heic: not a PNG, JPEG, WebP or GIF image",
            ),
            (
                file_name,
                file("empty.md", b"", 0).as_str(),
                "empty.md: this file is empty",
            ),
            (
                "HEY_COMPUTER_REPLY_TO",
                "the last one",
                "There is no conversation “the last one”",
            ),
        ] {
            let tools = bench.tools_with(&daemon, bench.settings(), vec![], [(name, value)]);
            let mut window = bench.open(Opened::Ask(None), &tools);
            assert_eq!(window.error().await, problem);
            window.submit("x").await;
            assert_eq!(window.error().await, problem, "and again");
            window.cancel().await;
            window.closed().await;
        }
        assert!(daemon.asked().is_empty());
    }

    #[tokio::test]
    async fn an_unknown_conversation_can_be_left() {
        let bench = Bench::new("ask-unknown");
        let daemon = FakeDaemon::start(&bench);
        let problem = "There is no conversation “the last”";
        let open = |file: &str| {
            let args = vec!["the last".to_string()];
            let variables = [("HEY_COMPUTER_ATTACH_FILE", file)];
            let tools = bench.tools_with(&daemon, bench.settings(), args, variables);
            bench.open(Opened::Ask(None), &tools)
        };
        let mut window = open("");
        assert_eq!(window.error().await, problem);
        window.submit("x").await;
        assert_eq!(window.error().await, problem);
        window.submit("/new x").await;
        assert!(window.closed().await);
        let new = Asked {
            new: true,
            ..question("x")
        };
        assert_eq!(asked(&daemon), [new]);

        // But not with files that nobody takes
        let mut window = open("/nowhere/a.md");
        window.submit("/new x").await;
        for _ in 0..2 {
            assert_eq!(window.error().await, "a.md is not there any more");
            window.page.error = None;
        }
        window.cancel().await;
        window.closed().await;
        assert_eq!(asked(&daemon).len(), 1);
    }

    #[tokio::test]
    async fn a_reason_names_no_directory() {
        let bench = Bench::new("ask-named");
        let daemon = FakeDaemon::start(&bench);
        daemon.answer(|request| match request {
            Request::Ask { attachments, .. } => {
                let path = attachments[0].path.display();
                let message = format!("checking attachment {path}: too old");
                Some(Reply::Error { message })
            }
            _ => None,
        });
        let file = bench.dir().join("note.md");
        std::fs::write(&file, "a note").unwrap();
        let file = file.display().to_string();
        let variables = [("HEY_COMPUTER_ATTACH_FILE", file.as_str())];
        let tools = bench.tools_with(&daemon, bench.settings(), vec![], variables);
        let mut window = bench.open(Opened::Ask(None), &tools);
        window.until(known).await;
        window.submit("x").await;
        assert_eq!(window.error().await, "checking attachment note.md: too old");
        window.cancel().await;
    }

    #[tokio::test]
    async fn offline_and_locked_are_seen() {
        let bench = Bench::new("ask-offline");
        let daemon = FakeDaemon::start(&bench);
        let tools = bench.tools_with(
            &daemon,
            poses(&bench),
            vec![],
            [("HEY_COMPUTER_POSE", "with-headphones")],
        );
        let state = |agent: AgentState| {
            move |request: &Request| match request {
                Request::Status => match made_up(request) {
                    Reply::Status(status) => Some(Reply::Status(Status {
                        agent,
                        active_threads: vec![],
                        needs_attention_count: 0,
                        speak: false,
                        ..status
                    })),
                    _ => None,
                },
                _ => None,
            }
        };
        let commands = "/deep · /fast · /carbon · /new · /speak";
        for (agent, status, hint, picture, accent) in [
            (
                AgentState::Ready,
                None,
                commands,
                "with-headphones",
                Accent::Tertiary,
            ),
            (
                AgentState::Starting,
                Some("Starting…"),
                commands,
                "with-headphones",
                Accent::Tertiary,
            ),
            (
                AgentState::Locked,
                Some("Locked"),
                commands,
                "with-shield",
                Accent::Off,
            ),
            (
                AgentState::Down,
                Some("Offline"),
                "Computer is not running",
                "sleepy",
                Accent::Off,
            ),
        ] {
            daemon.answer(state(agent));
            let mut window = bench.open(Opened::Ask(None), &tools);
            let page = window
                .until(|page| !page.view.id.is_empty() && page.view.status.as_deref() == status)
                .await;
            assert_eq!(page.view.status.as_deref(), status);
            assert_eq!(page.view.hint.as_deref(), Some(hint));
            assert_eq!((pose(page), page.view.accent), (picture, accent));
            window.cancel().await;
        }

        daemon.answer(|_| {
            let (reason, message) = (FailReason::KeyringLocked, "locked".to_string());
            Some(Reply::Failed {
                id: 1,
                reason,
                message,
            })
        });
        let mut window = bench.open(Opened::Ask(None), &tools);
        window
            .until(|page| page.view.status.as_deref() == Some("Locked"))
            .await;
        window.cancel().await;

        daemon.refuse(crate::node::NOT_CONNECTED);
        let mut window = bench.open(Opened::Ask(None), &tools);
        let page = window
            .until(|page| page.view.status.as_deref() == Some("Offline"))
            .await;
        assert_eq!(page.view.hint.as_deref(), Some("Computer is offline"));
        // It can still be tried
        window.submit("x").await;
        assert_eq!(window.error().await, "Computer is offline");
        window.cancel().await;
    }

    #[tokio::test]
    async fn the_line_in_the_field_has_an_end() {
        let bench = Bench::new("ask-line");
        let daemon = FakeDaemon::start(&bench);
        let hint = async |context: &str| {
            let variables = [("HEY_COMPUTER_CONTEXT", context)];
            let tools = bench.tools_with(&daemon, bench.settings(), vec![], variables);
            let mut window = bench.open(Opened::Ask(None), &tools);
            let page = window.until(known).await;
            let hint = page.view.hint.clone().unwrap();
            window.cancel().await;
            hint
        };
        // Without room for the commands
        assert_eq!(
            hint("A song").await,
            "A song · 1 needs your input · Spoken answers on"
        );
        let long = hint(&"long ".repeat(30)).await;
        assert!(
            long.chars().count() <= MAX_HINT && long.ends_with('…'),
            "{long}"
        );
    }

    #[tokio::test]
    async fn commands_do_not_ask() {
        let bench = Bench::new("ask-commands");
        let daemon = FakeDaemon::start(&bench);
        for (typed, call, woken) in [
            ("/speak", "speak toggle", 1),
            ("/tts ", "speak toggle", 2),
            ("/distill", "distill", 3),
            ("/memory", "view --memory", 3),
        ] {
            // Also in a reply
            let tools = bench.tools_with(&daemon, bench.settings(), vec!["41".into()], []);
            let mut window = bench.open(Opened::Ask(None), &tools);
            window.until(|page| !page.view.id.is_empty()).await;
            window.submit(typed).await;
            assert!(window.closed().await);
            tools.settle().await;
            assert_eq!(bench.calls("hey-computer").last().unwrap(), call);
            assert_eq!(bench.calls("wake").len(), woken, "{typed}");
        }
        assert!(daemon.asked().is_empty());

        bench.program("hey-computer", "echo 'no such voice' >&2; exit 1");
        let mut window = bench.open(Opened::Ask(None), &bench.tools(&daemon));
        window.until(|page| !page.view.id.is_empty()).await;
        window.submit("/speak").await;
        let said = window.error().await;
        assert_eq!(said, "Spoken answers could not be switched: no such voice");
        let settings = Settings {
            program: Some(bench.dir().join("nothing")),
            ..bench.settings()
        };
        let tools = bench.tools_with(&daemon, settings, vec![], []);
        let mut window = bench.open(Opened::Ask(None), &tools);
        window.until(|page| !page.view.id.is_empty()).await;
        window.submit("/memory").await;
        let said = window.error().await;
        assert!(
            said.starts_with("Hey Computer could not be opened: "),
            "{said}"
        );
        assert!(!window.page.closed);
    }

    #[tokio::test]
    async fn files_on_the_screen_come_after_the_window() {
        let bench = Bench::new("ask-context");
        let daemon = FakeDaemon::start(&bench);
        let (settings, places) = desktop::desktop(&bench);
        let settings = Settings {
            poses: poses(&bench).poses,
            ..settings
        };
        let note = bench.dir().join("note.md");
        std::fs::write(&note, "# Garden").unwrap();
        desktop::select(&bench, bench.dir(), &[&note], None);
        let tools = bench.tools_with(&daemon, settings, vec![], []);
        let mut window = open_on(&tools, places.clone(), &bench);
        window.until(|page| !page.view.id.is_empty()).await;
        assert_eq!(
            window.page.view.placeholder.as_deref(),
            Some("Ask Computer…")
        );
        let known =
            |page: &Shown| page.view.placeholder.as_deref() == Some("Ask Computer about note.md…");
        assert_eq!(pose(window.until(known).await), "with-notebook");
        window.submit("x").await;
        assert!(window.closed().await);
        let new = Asked {
            new: true,
            attached: vec![note.clone()],
            ..question("x")
        };
        assert_eq!(asked(&daemon), [new]);

        // A question that is faster waits for them
        bench.program("ya", "sleep 0.3; cat \"$dir/snapshot.json\" >\"$5\"");
        let mut window = open_on(&tools, places, &bench);
        window.until(|page| !page.view.id.is_empty()).await;
        window.submit("y").await;
        window
            .until(|page| page.view.status.as_deref() == Some("Sending…"))
            .await;
        assert_eq!(asked(&daemon).len(), 1);
        assert!(window.closed().await);
        assert_eq!(asked(&daemon).pop().unwrap().attached, [note]);
    }

    #[tokio::test]
    async fn a_question_does_not_wait_forever() {
        let bench = Bench::new("ask-patience");
        let daemon = FakeDaemon::start(&bench);
        let (settings, places) = desktop::desktop(&bench);
        desktop::select(&bench, bench.dir(), &[], None);
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/src/menus/testdata/ask");
        // Each step is within its own limit
        bench.program("hyprctl", &format!("sleep 0.9; cat '{data}'/\"$1\".json"));
        bench.program("tmux", "sleep 0.9; echo '302 @1'");
        let tools = bench.tools_with(&daemon, settings, vec![], []);
        let mut window = open_on(&tools, places, &bench);
        window.until(|page| !page.view.id.is_empty()).await;
        let started = Instant::now();
        window.submit("x").await;
        assert!(window.closed().await);
        assert!(started.elapsed() >= PATIENCE && started.elapsed() < PATIENCE * 2);
        assert_eq!(asked(&daemon), [question("x")]);
    }

    #[tokio::test]
    async fn what_the_caller_says_comes_before_the_screen() {
        let bench = Bench::new("ask-not-alone");
        let daemon = FakeDaemon::start(&bench);
        let (settings, places) = desktop::desktop(&bench);
        desktop::select(&bench, bench.dir(), &[], None);
        let file = |name: &str, content: &[u8]| {
            let path = bench.dir().join(name);
            std::fs::write(&path, content).unwrap();
            path.display().to_string()
        };
        for (name, value) in [
            ("REPLY_TO", "41"),
            ("ATTACH_FILE", file("a.md", b"a").as_str()),
            ("ATTACH_IMAGE", file("a.png", desktop::PNG).as_str()),
        ] {
            let variables = [(&*format!("HEY_COMPUTER_{name}"), value)];
            let tools = bench.tools_with(&daemon, settings.clone(), vec![], variables);
            let mut window = open_on(&tools, places.clone(), &bench);
            window.until(known).await;
            window.cancel().await;
            window.closed().await;
        }
        assert!(bench.calls("hyprctl").is_empty());
        // A project does not say which files
        let tools = bench.tools_with(
            &daemon,
            settings,
            vec![],
            [("HEY_COMPUTER_PROJECT", "garden")],
        );
        let mut window = open_on(&tools, places, &bench);
        window
            .until(|page| {
                page.view
                    .placeholder
                    .as_deref()
                    .is_some_and(|p| p.ends_with("/…"))
            })
            .await;
        assert_eq!(bench.calls("hyprctl").len(), 2);
        window.cancel().await;
    }

    #[tokio::test]
    async fn as_a_page_of_another_menu_it_returns_and_looks_at_nothing() {
        let bench = Bench::new("ask-nested");
        let daemon = FakeDaemon::start(&bench);
        let (settings, places) = desktop::desktop(&bench);
        desktop::select(&bench, bench.dir(), &[], None);
        // Of the caller of the other menu
        let tools = bench.tools_with(
            &daemon,
            settings,
            vec!["7".into()],
            [("HEY_COMPUTER_PROJECT", "other")],
        );
        let (mut shell, mut window) = bench.window();
        let menu = tokio::spawn(async move {
            let about = || About {
                reply_to: Some(41),
                interrupt: true,
                context: Some("Plan the garden".to_string()),
                ..About::default()
            };
            let first = run_in(
                &tools,
                &mut shell,
                Some("history"),
                Some(about()),
                Some(places.clone()),
            )
            .await;
            let second = run_in(
                &tools,
                &mut shell,
                Some("history"),
                Some(about()),
                Some(places),
            )
            .await;
            (first, second)
        });
        let page = window.until(known).await;
        assert_eq!(page.view.parent.as_deref(), Some("history"));
        assert_eq!(page.view.placeholder.as_deref(), Some("Nudge #41…"));
        assert!(
            page.view
                .hint
                .as_deref()
                .unwrap()
                .starts_with("Plan the garden · 1 needs your input")
        );
        window.back().await;
        window.until(|page| !known(page)).await;
        window.submit("x").await;
        assert_eq!(menu.await.unwrap(), (End::Back, End::Closed));
        assert_eq!(
            asked(&daemon),
            [Asked {
                reply_to: Some(41),
                interrupt: true,
                ..question("x")
            }]
        );
        assert!(bench.calls("hyprctl").is_empty());
    }
}
