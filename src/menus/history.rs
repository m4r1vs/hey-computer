//! The conversations, active ones first. In `list` is what all four lists do the same way.

use self::list::{Answer, Board, List, Next, line, offer};
use super::shell::{Action, Icon, Row, Shell, State, View};
use super::subject::Subject;
use super::text::{ago, clean, fill, trunc};
use super::tools::Tools;
use super::{About, End, Page};
use crate::copy;
use crate::store::{self, HistoryActiveThread, HistoryFeed, HistoryItem, TurnOrigin, TurnStatus};

/// Whether the menu is built. The Home Manager module reads this line and registers it then.
pub const READY: bool = true;

/// In the field.
const ICON: &str = "conversation";

/// How many conversations are asked for. Active ones come on top.
const LIMIT: usize = 60;

pub async fn run(tools: &Tools, shell: &mut Shell, parent: Option<&str>) -> End {
    let (board, news) = Board::new(tools, shell);
    let menu = History {
        board,
        parent: parent.map(str::to_string),
        feed: None,
    };
    list::run(menu, news, tools, shell).await
}

struct History {
    board: Board<HistoryFeed, Copied>,
    parent: Option<String>,
    feed: Option<HistoryFeed>,
}

/// A text of a turn that the daemon was asked for, to copy it.
struct Copied {
    row: String,
    what: What,
    text: Answer<Option<String>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Prompt,
    Answer,
}

/// A row, which is a whole conversation.
enum Talk<'a> {
    Active(&'a HistoryActiveThread),
    Past(&'a HistoryItem),
}

impl Talk<'_> {
    fn conversation(&self) -> u64 {
        match self {
            Self::Active(thread) => thread.conversation_id,
            Self::Past(item) => item.conversation_id,
        }
    }

    /// The latest one.
    fn turn(&self) -> u64 {
        match self {
            Self::Active(thread) => thread.id,
            Self::Past(item) => item.id,
        }
    }

    fn title(&self) -> String {
        let (title, request) = match self {
            Self::Active(thread) => (&thread.title, &thread.request),
            Self::Past(item) => (&item.title, &item.request_preview),
        };
        let mut title = clean(title);
        if title.is_empty() {
            title = clean(request);
        }
        if title.is_empty() {
            title.clone_from(&copy::shared().menus.row.untitled);
        }
        title
    }

    /// `#41`, with the turn if that has another number.
    fn number(&self) -> String {
        let (conversation, turn) = (self.conversation(), self.turn());
        if conversation == turn {
            format!("#{conversation}")
        } else {
            format!("#{conversation} (turn #{turn})")
        }
    }
}

/// Icon, state and label of an active thread, and what there is to say about it.
fn activity(thread: &HistoryActiveThread) -> (&'static str, State, &'static str, String) {
    let words = copy::shared();
    match thread.status {
        TurnStatus::NeedsAttention => {
            let question = thread.pending_question.as_ref();
            let question = question.map_or(String::new(), |asked| trunc(&asked.question, 68));
            ("question", State::Urgent, &words.turn.needs_input, question)
        }
        TurnStatus::Queued => (
            "schedule",
            State::Other,
            &words.menus.history.queued,
            String::new(),
        ),
        _ => {
            let doing = trunc(thread.latest_status.as_deref().unwrap_or_default(), 68);
            (
                "working",
                State::Active,
                &words.menus.history.working,
                doing,
            )
        }
    }
}

impl History {
    fn icon(&self, item: &HistoryItem) -> String {
        let schedule = item.schedule_name.as_deref().unwrap_or_default();
        let own = self.board.tools.settings.schedules.get(schedule);
        let icon = match (item.status, item.origin) {
            (TurnStatus::Failed | TurnStatus::Cancelled, _) => "failed",
            _ if own.is_some_and(|look| look.icon.is_some()) => {
                return own.and_then(|look| look.icon.clone()).unwrap_or_default();
            }
            (_, TurnOrigin::Distill) => "distill",
            (_, TurnOrigin::Schedule | TurnOrigin::ScheduleScript) => "schedule",
            _ if !schedule.is_empty() => "schedule",
            (_, TurnOrigin::Voice) => "voice",
            _ => "typed",
        };
        icon.to_string()
    }

    /// What is active has its state on the right, everything else its time.
    fn active_row(&self, thread: &HistoryActiveThread) -> Row {
        let words = &copy::shared().menus.row;
        let (icon, state, label, detail) = activity(thread);
        let talk = Talk::Active(thread);
        let project = thread.project_slug.as_deref().unwrap_or_default();
        let question = thread.pending_question.as_ref();
        let keywords = [
            "active conversation thread",
            thread.status.as_str(),
            "needs input",
            &thread.profile,
            project,
            &format!("#{} #{}", thread.conversation_id, thread.id),
            &thread.request,
            thread.latest_status.as_deref().unwrap_or_default(),
            question.map_or("", |asked| &asked.question),
            // Also what is cut off below
            &thread.title,
        ]
        .join(" ");
        Row {
            subtitle: line([project, &detail]),
            keywords: Some(clean(&keywords)),
            state: Some(state)
                .filter(|s| *s != State::Other)
                .into_iter()
                .collect(),
            actions: vec![
                Action::new("open", &words.open),
                Action::new("reply", &words.reply).key("alt+r"),
                Action::new("copy-prompt", &words.copy).key("alt+c"),
                Action::new("cancel", &words.cancel)
                    .key("alt+x")
                    .confirm(&copy::shared().menus.history.cancel_confirm),
                Action::new("more", &words.more).key("alt+m"),
                Action::new("copy-id", COPY_ID).key("alt+i"),
            ],
            ..Row::new(talk.conversation().to_string(), trunc(&talk.title(), 56))
        }
        .icon(icon)
        .hint(label)
    }

    fn past_row(&self, item: &HistoryItem, now_ms: i64) -> Row {
        let all = copy::shared();
        let (words, row) = (&all.menus.history, &all.menus.row);
        let talk = Talk::Past(item);
        let project = item.project_slug.as_deref().unwrap_or_default();
        let ended = match item.status {
            TurnStatus::Failed => &words.failed,
            TurnStatus::Cancelled => &all.turn.cancelled,
            _ => "",
        };
        let turns = match item.turn_count {
            0 | 1 => String::new(),
            n => fill(&words.turns, "n", n),
        };
        // Of a failed one the preview is the error, which the app explains better
        let preview = match (ended, item.widget_count) {
            ("", _) if !clean(&item.answer_preview).is_empty() => trunc(&item.answer_preview, 90),
            ("", 1) => words.one_widget.clone(),
            ("", n) if n > 1 => fill(&words.widgets, "n", n),
            _ => String::new(),
        };
        let date = store::format_local_timestamp(item.created_at_ms);
        let keywords = [
            &format!("#{} #{}", item.conversation_id, item.id),
            item.origin.as_str(),
            item.lane.as_str(),
            &item.profile,
            item.status.as_str(),
            item.schedule_name.as_deref().unwrap_or_default(),
            project,
            date.get(..10).unwrap_or_default(),
            &item.title,
            &item.answer_preview,
        ]
        .join(" ");
        Row {
            subtitle: line([ended, project, &turns, &preview]),
            keywords: Some(clean(&keywords)),
            icon: Some(Icon::named(self.icon(item))),
            actions: vec![
                Action::new("open", &row.open),
                Action::new("reply", &row.reply).key("alt+r"),
                Action::new("copy-answer", &row.copy).key("alt+c"),
                Action::new("more", &row.more).key("alt+m"),
                Action::new("copy-id", COPY_ID).key("alt+i"),
            ],
            ..Row::new(talk.conversation().to_string(), trunc(&talk.title(), 52))
        }
        .hint(ago(item.created_at_ms, now_ms))
    }

    fn find(&self, row: &str) -> Option<Talk<'_>> {
        let feed = self.feed.as_ref()?;
        let id: u64 = row.parse().ok()?;
        let active = feed.active_threads.iter();
        let mut active = active.filter(|t| t.conversation_id == id).map(Talk::Active);
        active.next().or_else(|| {
            let mut past = feed.items.iter().filter(|i| i.conversation_id == id);
            past.next().map(Talk::Past)
        })
    }

    fn actions(&self, row: &str) -> Option<(View, Vec<Row>)> {
        let talk = self.find(row)?;
        let words = &copy::shared().menus.history;
        let number = format!("#{}", talk.conversation());
        let conversation = fill(&words.conversation, "id", talk.conversation());
        let copies = [
            offer("copy-prompt", "copy", &words.copy_prompt, ""),
            offer("copy-id", "copy-id", &words.copy_id, &number),
        ];
        let (subject, mut rows) = match &talk {
            Talk::Active(thread) => {
                let (icon, state, label, detail) = activity(thread);
                let subject = Subject {
                    icon: icon.to_string(),
                    state,
                    title: talk.title(),
                    label: label.to_string(),
                    detail: if detail.is_empty() {
                        conversation
                    } else {
                        detail
                    },
                };
                let cancel = Action::new("cancel", &words.cancel).confirm(&words.cancel_confirm);
                let rows = vec![
                    offer("open", "window", &words.open_live, ""),
                    offer(
                        "reply",
                        "reply",
                        &copy::shared().menus.row.reply,
                        &words.reply_hint,
                    ),
                    offer("steer", "steer", &words.steer, &words.steer_hint),
                    Row {
                        actions: vec![cancel],
                        ..offer("cancel", "stop", &words.cancel, "")
                    },
                ];
                (subject, rows)
            }
            Talk::Past(item) => {
                let subject = Subject {
                    icon: self.icon(item),
                    title: talk.title(),
                    label: conversation,
                    detail: if item.id == item.conversation_id {
                        String::new()
                    } else {
                        fill(&words.turn, "id", item.id)
                    },
                    ..Subject::default()
                };
                let rows = vec![
                    offer("open", "window", &copy::shared().menus.row.open, ""),
                    offer(
                        "follow-up",
                        "compose",
                        &words.follow_up,
                        &words.follow_up_hint,
                    ),
                    offer("reply", "reply", &words.quick_reply, ""),
                    offer("copy-answer", "copy", &words.copy_answer, ""),
                ];
                (subject, rows)
            }
        };
        rows.extend(copies);
        let page = subject.page("conversation", row, HOME, &words.actions);
        Some((list::actions(page, ICON), rows))
    }

    /// `ask` about a conversation, or with nothing given a new one.
    fn ask(&self, about: About) -> Next {
        Next::Open(Page::Ask(Some(about)))
    }

    /// The list has only the beginning of a text.
    fn copy_turn(&mut self, row: &str, action: &str, turn: u64, what: What) {
        let daemon = self.board.tools.daemon.clone();
        let (action, row) = (action.to_string(), row.to_string());
        self.board.ask(&row.clone(), &action, async move {
            let text = daemon.turn(turn).await.map(|turn| {
                turn.map(|turn| match what {
                    What::Prompt => turn.request,
                    What::Answer => turn.answer,
                })
            });
            Copied { row, what, text }
        });
    }
}

const HOME: &str = "history";
/// Short, for the line of keys.
const COPY_ID: &str = "Copy ID";
const NEW: &str = "ask";
const SCHEDULES: &str = "schedules";

impl List for History {
    type Found = HistoryFeed;
    type Extra = Copied;

    fn board(&mut self) -> &mut Board<HistoryFeed, Copied> {
        &mut self.board
    }

    fn load(&self) -> impl Future<Output = Answer<HistoryFeed>> + Send + 'static {
        let daemon = self.board.tools.daemon.clone();
        async move { daemon.history(LIMIT).await }
    }

    fn take(&mut self, feed: HistoryFeed) {
        self.feed = Some(feed);
    }

    fn page(&self) -> (View, Vec<Row>) {
        let words = copy::shared();
        let view = View {
            parent: self.parent.clone(),
            icon: Some(Icon::named(ICON)),
            busy: self.feed.is_none() && self.board.loading(),
            ..View::list(HOME, &words.menus.history.placeholder)
        };
        let Some(feed) = &self.feed else {
            return (view, Vec::new());
        };
        let mut rows: Vec<Row> = feed
            .active_threads
            .iter()
            .map(|t| self.active_row(t))
            .collect();
        rows.extend(
            feed.items
                .iter()
                .map(|item| self.past_row(item, feed.now_ms)),
        );
        if rows.is_empty() {
            rows.push(offer(
                NEW,
                "ask",
                &words.ask.placeholder,
                &words.empty.conversations,
            ));
            rows.push(offer(
                SCHEDULES,
                "clock",
                &words.menus.history.schedules,
                "",
            ));
        }
        (view, rows)
    }

    fn submenu(&self, row: &str) -> Option<(View, Vec<Row>)> {
        self.actions(row)
    }

    fn act(&mut self, row: &str, action: &str) -> Next {
        match row {
            NEW => return self.ask(About::default()),
            SCHEDULES => return Next::Open(Page::Schedules),
            _ => {}
        }
        let Some(talk) = self.find(row) else {
            return Next::Stay;
        };
        let words = &copy::shared().menus.history;
        let (conversation, turn, number) = (talk.conversation(), talk.turn(), talk.number());
        let about = About {
            reply_to: Some(match talk {
                Talk::Active(_) => conversation,
                Talk::Past(_) => turn,
            }),
            context: Some(talk.title()),
            ..About::default()
        };
        let turn_id = turn.to_string();
        let view = ["view", "--turn-id", &turn_id, "--focus-composer"];
        match action {
            "follow-up" => self.board.open(&view),
            "reply" => return self.ask(about),
            "steer" => {
                return self.ask(About {
                    interrupt: true,
                    ..about
                });
            }
            "cancel" => {
                let daemon = self.board.tools.daemon.clone();
                self.board.act(row, action, async move {
                    match daemon.cancel(conversation).await? {
                        Some(_) => Ok(copy::shared().turn.cancelled.clone()),
                        None => Err(list::said(&words.nothing_to_cancel)),
                    }
                });
            }
            "copy-prompt" => self.copy_turn(row, action, turn, What::Prompt),
            "copy-answer" => self.copy_turn(row, action, turn, What::Answer),
            "copy-id" => self.board.copy_as(number, &words.copied_id),
            _ => self.board.open(&view[..3]),
        }
        Next::Stay
    }

    fn extra(&mut self, copied: Copied) {
        let words = &copy::shared().menus.history;
        let (missing, said) = match copied.what {
            What::Prompt => (&words.no_prompt, &words.copied_prompt),
            What::Answer => (&words.no_answer, &words.copied_answer),
        };
        let (text, missing) = match copied.text {
            Ok(text) => (text.filter(|t| !t.trim().is_empty()), missing.clone()),
            Err(failure) => (None, failure.to_string()),
        };
        // The prompt is in the list as well, only shorter. So it can be copied without the daemon
        let text = text.or_else(|| {
            let talk = self.find(&copied.row)?;
            (copied.what == What::Prompt).then(|| match talk {
                Talk::Active(thread) if !thread.request.trim().is_empty() => thread.request.clone(),
                talk => talk.title(),
            })
        });
        match text {
            Some(text) => self.board.copy_as(text, said),
            None => self.board.window.error(missing),
        }
    }
}

/// What conversations, projects, schedules and coding sessions have in common: a page of rows, a
/// page of actions for each of them, and one way to load, act and say what came of it.
///
/// - The daemon is asked in tasks, so the window always reacts. What is on the page stays when a
///   request fails, with the error above it.
/// - Only the newest request for the list counts, an older one is given up.
/// - An action goes on without the window and then says in a notification that it failed. While it
///   works, its row is busy; after it, the list is loaded again before its note is shown.
/// - Nothing is sent twice. A page that is sent again would take away the question that the shell
///   asks before a deletion.
pub(super) mod list {
    use std::collections::BTreeMap;

    use tokio::sync::mpsc;
    use tokio::task::AbortHandle;

    use super::super::daemon::Failure;
    use super::super::shell::{FromShell, Icon, Pick, Row, Sender, Shell, State, View};
    use super::super::text;
    use super::super::tools::Tools;
    use super::super::{End, Page, open};
    use crate::config::Present;
    use crate::copy;
    use crate::notify::{self, compose};
    use crate::present::{self, Urgency};

    pub type Answer<T> = Result<T, Failure>;

    /// What the tasks of a menu report.
    pub enum News<T, X> {
        Loaded(Answer<T>),
        /// An action, with what to say if it worked.
        Acted {
            row: String,
            action: String,
            done: Answer<String>,
        },
        Extra(X),
    }

    pub enum Next {
        Stay,
        Back,
        Open(Page),
    }

    pub trait List: Send + Sized {
        /// The answer of the daemon with the rows.
        type Found: Send + 'static;
        /// What else a menu asks for.
        type Extra: Send + 'static;

        fn board(&mut self) -> &mut Board<Self::Found, Self::Extra>;
        fn load(&self) -> impl Future<Output = Answer<Self::Found>> + Send + 'static;
        fn take(&mut self, found: Self::Found);
        /// The list as it is known now.
        fn page(&self) -> (View, Vec<Row>);
        /// The actions for a row, `None` if it is gone. The id of each is one for [`Self::act`].
        fn submenu(&self, row: &str) -> Option<(View, Vec<Row>)>;
        fn act(&mut self, row: &str, action: &str) -> Next;

        fn extra(&mut self, _: Self::Extra) {}
        /// Text that is no row.
        fn typed(&mut self, _text: &str) {}
        /// Whether there was something to leave on the page of the list itself.
        fn leave(&mut self) -> bool {
            false
        }
        /// What is wrong with an answer that has its rows.
        fn warning(&self) -> Option<String> {
            None
        }
        /// Whether the submenu stays after an action that worked.
        fn stays(&self, _action: &str) -> bool {
            false
        }
        /// Whether leaving a submenu loads the list again.
        fn refreshes(&self) -> bool {
            false
        }
        /// A submenu was opened.
        fn opened(&mut self, _row: &str) {}
    }

    struct Acting {
        action: String,
        /// It worked, only the new list is not there yet.
        done: bool,
    }

    /// The window of a list, and the tasks behind it.
    pub struct Board<T, X> {
        pub tools: Tools,
        pub window: Sender,
        news: mpsc::UnboundedSender<News<T, X>>,
        loading: Option<AbortHandle>,
        /// By row.
        acting: BTreeMap<String, Acting>,
        note: Option<String>,
        /// Whether the next list only comes because of an action, whose result counts more than a warning.
        acted: bool,
        /// The row whose actions are shown.
        about: Option<String>,
        /// What the window has.
        shown: Option<(View, Vec<Row>)>,
    }

    impl<T, X> Drop for Board<T, X> {
        fn drop(&mut self) {
            if let Some(loading) = &self.loading {
                loading.abort();
            }
        }
    }

    impl<T: Send + 'static, X: Send + 'static> Board<T, X> {
        pub fn new(tools: &Tools, shell: &Shell) -> (Self, mpsc::UnboundedReceiver<News<T, X>>) {
            let (news, received) = mpsc::unbounded_channel();
            let board = Self {
                tools: tools.clone(),
                window: shell.sender(),
                news,
                loading: None,
                acting: BTreeMap::new(),
                note: None,
                acted: false,
                about: None,
                shown: None,
            };
            (board, received)
        }

        pub fn loading(&self) -> bool {
            self.loading.is_some()
        }

        /// Starts `hey-computer ARGS` and closes the window, see [`Tools::open`].
        pub fn open(&self, args: &[&str]) {
            self.tools.open(&self.window, args);
        }

        /// Copies a text and closes the window. A notification has its beginning, or why not.
        pub fn copy(&self, text: String) {
            self.window.close();
            self.tools.copy(text);
        }

        /// The same for a text that nobody else should read. The notification is only `said`.
        pub fn copy_as(&self, text: String, said: &str) {
            self.window.close();
            let (tools, window) = (self.tools.clone(), self.window.clone());
            let said = said.to_string();
            self.tools.spawn(async move {
                // Its own notification would have the beginning of the text
                let silent = Present {
                    notifications: false,
                    ..tools.config.present.clone()
                };
                match present::copy_to_clipboard(&silent, &text).await {
                    Ok(()) => tell(&tools, &said).await,
                    Err(why) => tools.report(&window, NOT_COPIED, &why.to_string()).await,
                }
            });
        }

        /// Says what was done by an action that closed the window, which otherwise says it itself.
        pub fn tell(&self, said: String) {
            let tools = self.tools.clone();
            self.tools.spawn(async move { tell(&tools, &said).await });
        }

        /// Changes something at the daemon, also if the window closes meanwhile.
        pub fn act(
            &mut self,
            row: &str,
            action: &str,
            job: impl Future<Output = Answer<String>> + Send + 'static,
        ) {
            self.starts(row, action);
            let (tools, window, news) =
                (self.tools.clone(), self.window.clone(), self.news.clone());
            let (row, action) = (row.to_string(), action.to_string());
            self.tools.spawn(async move {
                let done = job.await;
                match &done {
                    Ok(_) => tools.wake(),
                    Err(failure) => tools.fail(&window, failure).await,
                }
                let _ = news.send(News::Acted { row, action, done });
            });
        }

        /// Asks for something that only this window needs. The row is busy until then.
        pub fn ask(
            &mut self,
            row: &str,
            action: &str,
            job: impl Future<Output = X> + Send + 'static,
        ) {
            self.starts(row, action);
            // Done with whatever comes
            self.acting
                .entry(row.to_string())
                .and_modify(|a| a.done = true);
            self.fetch(job);
        }

        /// The same without a row that waits for it.
        pub fn fetch(&self, job: impl Future<Output = X> + Send + 'static) {
            let news = self.news.clone();
            tokio::spawn(async move {
                let _ = news.send(News::Extra(job.await));
            });
        }

        fn starts(&mut self, row: &str, action: &str) {
            let (action, done) = (action.to_string(), false);
            self.acting.insert(row.to_string(), Acting { action, done });
        }

        fn load(&mut self, job: impl Future<Output = Answer<T>> + Send + 'static) {
            let news = self.news.clone();
            let task = tokio::spawn(async move {
                let _ = news.send(News::Loaded(job.await));
            });
            if let Some(older) = self.loading.replace(task.abort_handle()) {
                older.abort();
            }
        }

        /// Sends what is new. `select` is the row to select on a page that is opened.
        fn show(&mut self, mut view: View, mut rows: Vec<Row>, select: Option<String>) {
            for row in &mut rows {
                let busy = match &self.about {
                    Some(about) => self.acting.get(about).is_some_and(|a| a.action == row.id),
                    None => self.acting.contains_key(&row.id),
                };
                if busy {
                    row.state.push(State::Busy);
                }
            }
            // Only once, as it would empty the field again, and not on the way back from a submenu,
            // where the text of the list is still wanted
            let query = view.query.take();
            let (old_view, old_rows) = match self.shown.take() {
                Some((view, rows)) => (Some(view), rows),
                None => (None, Vec::new()),
            };
            let new = old_view.as_ref().is_none_or(|old| old.id != view.id);
            // The rows of a page that is already open come before the rest. With `other` first, the
            // typed text would be the only row for a moment, and stay selected above better ones
            if !new && rows != old_rows {
                self.window.set(rows.clone());
            }
            if select.is_some() || old_view.as_ref() != Some(&view) {
                let query = query.filter(|_| new && select.is_none());
                self.window.view(View {
                    select,
                    query,
                    ..view.clone()
                });
            }
            // A new page has no rows, and says with the first ones that it can be shown
            if new && !(rows.is_empty() && view.busy) {
                self.window.set(rows.clone());
            }
            self.shown = Some((view, rows));
        }
    }

    /// As `present` says it.
    const NOT_COPIED: &str = "Cannot copy";

    async fn tell(tools: &Tools, said: &str) {
        let notice = compose::notice(&copy::shared().brand.app, said, Urgency::Low);
        if let Err(error) = notify::show_once(&tools.config.present, &notice).await {
            tracing::warn!("a notification could not be shown: {error}");
        }
    }

    /// Shows the page that is current now.
    fn draw<L: List>(menu: &mut L, select: Option<String>) {
        let about = menu.board().about.clone();
        let submenu = about.as_deref().and_then(|row| menu.submenu(row));
        let (view, rows) = match submenu {
            Some(submenu) => submenu,
            None => {
                menu.board().about = None;
                menu.page()
            }
        };
        menu.board().show(view, rows, select);
    }

    /// Loads the list, for the first time or again.
    pub fn load<L: List>(menu: &mut L) {
        let job = menu.load();
        menu.board().load(job);
    }

    fn news<L: List>(menu: &mut L, news: News<L::Found, L::Extra>) {
        match news {
            News::Loaded(answer) => {
                let board = menu.board();
                board.loading = None;
                board.acting.retain(|_, acting| !acting.done);
                let note = board.note.take();
                let acted = std::mem::take(&mut board.acted);
                let failure = match answer {
                    Ok(found) => {
                        menu.take(found);
                        menu.warning().filter(|_| !acted)
                    }
                    Err(failure) => Some(failure.to_string()),
                };
                draw(menu, None);
                let window = &menu.board().window;
                // The action worked, whatever became of the list
                note.into_iter().for_each(|note| window.note(note));
                failure
                    .into_iter()
                    .for_each(|failure| window.error(failure));
            }
            News::Acted { row, action, done } => {
                menu.board().acted = true;
                match done {
                    Ok(note) => {
                        let stays = menu.stays(&action);
                        let board = menu.board();
                        board.note = Some(note).filter(|note| !note.is_empty());
                        board
                            .acting
                            .entry(row.clone())
                            .and_modify(|a| a.done = true);
                        let leaves = !stays && board.about.as_ref() == Some(&row);
                        if leaves {
                            board.about = None;
                        }
                        draw(menu, leaves.then_some(row));
                        load(menu);
                    }
                    Err(failure) => {
                        menu.board().acting.remove(&row);
                        draw(menu, None);
                        // It knows better than the list how things are
                        if let Failure::Said(_) = failure {
                            load(menu);
                        }
                    }
                }
            }
            News::Extra(extra) => {
                menu.board().acting.retain(|_, acting| !acting.done);
                menu.extra(extra);
                draw(menu, None);
            }
        }
    }

    fn pick<L: List>(menu: &mut L, pick: Pick) -> Next {
        let board = menu.board();
        // From a page that was left meanwhile
        if board
            .shown
            .as_ref()
            .is_none_or(|(view, _)| view.id != pick.view)
        {
            return Next::Stay;
        }
        let (row, action) = match board.about.clone() {
            Some(about) => (about, pick.id),
            None => (pick.id, pick.action),
        };
        if row.is_empty() {
            menu.typed(&pick.query);
            draw(menu, None);
            return Next::Stay;
        }
        if menu.board().acting.contains_key(&row) {
            return Next::Stay;
        }
        if action == "more" {
            return more(menu, &row);
        }
        let next = menu.act(&row, &action);
        if let Next::Stay = next {
            draw(menu, None);
        }
        next
    }

    /// Opens the submenu of a row.
    pub fn more<L: List>(menu: &mut L, row: &str) -> Next {
        if menu.submenu(row).is_some() {
            menu.board().about = Some(row.to_string());
            menu.opened(row);
            draw(menu, None);
        }
        Next::Stay
    }

    fn back<L: List>(menu: &mut L) -> Next {
        if let Some(row) = menu.board().about.take() {
            draw(menu, Some(row));
            if menu.refreshes() {
                load(menu);
            }
        } else if menu.leave() {
            draw(menu, None);
        } else {
            return Next::Back;
        }
        Next::Stay
    }

    /// A menu from its first page to its end.
    pub async fn run<L: List>(
        mut menu: L,
        mut received: mpsc::UnboundedReceiver<News<L::Found, L::Extra>>,
        tools: &Tools,
        shell: &mut Shell,
    ) -> End {
        load(&mut menu);
        draw(&mut menu, None);
        loop {
            let next = tokio::select! {
                event = shell.next() => match event {
                    None => return End::Closed,
                    Some(FromShell::Pick(picked)) => pick(&mut menu, picked),
                    Some(FromShell::Back(_)) => back(&mut menu),
                    Some(_) => Next::Stay,
                },
                Some(some) = received.recv() => {
                    news(&mut menu, some);
                    Next::Stay
                }
            };
            match next {
                Next::Stay => {}
                Next::Back => return End::Back,
                Next::Open(page) => {
                    let from = menu.board().shown.take();
                    let from = from.map(|(view, _)| view.id).unwrap_or_default();
                    if let End::Closed = open(page, tools, shell, Some(&from)).await {
                        return End::Closed;
                    }
                    draw(&mut menu, None);
                }
            }
            if !shell.is_open() {
                return End::Closed;
            }
        }
    }

    /// The page of a submenu, with the icon of its list in the field. It opens without the text that
    /// it was left with.
    pub fn actions(page: View, icon: &str) -> View {
        View {
            columns: 2,
            icon: Some(Icon::named(icon)),
            query: Some(String::new()),
            ..page
        }
    }

    /// One of the actions of a submenu.
    pub fn offer(id: &str, icon: &str, title: &str, hint: &str) -> Row {
        Row::new(id, title).icon(icon).hint(hint)
    }

    /// The line below a title, if there is something to say.
    pub fn line<const N: usize>(parts: [&str; N]) -> Option<String> {
        Some(text::join(parts.map(text::clean))).filter(|line| !line.is_empty())
    }

    pub fn said(words: &str) -> Failure {
        Failure::Said(words.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::super::daemon::Failure;
    use super::super::settings::{ScheduleLook, Settings};
    use super::super::test::{Bench, FakeDaemon, Shown, Window};
    use super::*;
    use crate::protocol::{Reply, Request};

    fn action<'a>(row: &'a Row, id: &str) -> &'a Action {
        let mut actions = row.actions.iter();
        actions
            .find(|action| action.id == id)
            .unwrap_or_else(|| panic!("{row:?} has no {id}"))
    }

    fn keys(row: &Row) -> String {
        let keys = row.actions.iter().map(|action| {
            let key = action.key.as_deref().unwrap_or("enter");
            format!("{key}:{}", action.id)
        });
        keys.collect::<Vec<_>>().join(" ")
    }

    async fn opened(bench: &Bench, daemon: &FakeDaemon) -> (Window, Tools) {
        let looks = [("morning-digest", "morning-digest")].map(|(name, icon)| {
            let icon = Some(icon.to_string());
            (name.to_string(), ScheduleLook { title: None, icon })
        });
        let settings = Settings {
            schedules: looks.into(),
            ..bench.settings()
        };
        let tools = bench.tools_with(daemon, settings, vec![], []);
        let mut window = bench.open(Page::History, &tools);
        window
            .until(|page| !page.rows.is_empty() && !page.view.busy)
            .await;
        (window, tools)
    }

    fn on(id: &'static str) -> impl Fn(&Shown) -> bool {
        move |page| page.view.id == id && !page.rows.is_empty() && !page.view.busy
    }

    #[tokio::test]
    async fn the_window_opens_before_the_daemon_answers() {
        let bench = Bench::new("history-first");
        let daemon = FakeDaemon::start(&bench);
        daemon.hang();
        let mut window = bench.open(Page::History, &bench.tools(&daemon));
        let page = window.until(|page| page.view.id == "history").await;
        assert!(page.view.busy && page.rows.is_empty() && page.view.empty.is_none());
        assert_eq!(
            page.view.placeholder.as_deref(),
            Some("Search conversations…")
        );
        window.cancel().await;
        window.closed().await;
    }

    #[tokio::test]
    async fn active_ones_come_first_with_what_they_do() {
        let bench = Bench::new("history-rows");
        let daemon = FakeDaemon::start(&bench);
        let (mut window, _tools) = opened(&bench, &daemon).await;
        let page = &window.page;
        assert!(!page.view.busy);
        assert_eq!(page.ids(), ["41", "44", "45", "38", "37", "36"]);
        let shown: Vec<_> = page
            .rows
            .iter()
            .map(|row| {
                (
                    row.title.as_str(),
                    row.subtitle.as_deref().unwrap_or_default(),
                    row.hint.as_deref().unwrap_or_default(),
                    row.icon.as_ref().unwrap().name.as_deref().unwrap(),
                    row.state.first().copied().unwrap_or_default(),
                )
            })
            .collect();
        let none = State::Other;
        assert_eq!(
            shown,
            [
                (
                    "Plan the garden",
                    "garden · Raised beds or pots?",
                    "Needs your input",
                    "question",
                    State::Urgent
                ),
                (
                    "Compare two lamps",
                    "Reading the second data sheet",
                    "Working",
                    "working",
                    State::Active
                ),
                ("Name five herbs", "", "Queued", "schedule", none),
                (
                    "Bread without yeast",
                    "2 turns · Rye needs more water.",
                    "1h ago",
                    "typed",
                    none
                ),
                ("Broken question", "Failed", "yesterday", "failed", none),
                (
                    "Good morning",
                    "2 widgets",
                    "yesterday",
                    "morning-digest",
                    none
                ),
            ]
        );
        let words = page.row("41").keywords.as_deref().unwrap();
        for word in ["needs input", "active", "deep", "garden", "#41 #43", "pots"] {
            assert!(words.contains(word), "{word}: {words}");
        }
        let words = page.row("36").keywords.as_deref().unwrap();
        for word in ["#36", "schedule", "automated", "completed", "2026-12-2"] {
            assert!(words.contains(word), "{word}: {words}");
        }
        assert_eq!(
            keys(page.row("41")),
            "enter:open alt+r:reply alt+c:copy-prompt alt+x:cancel alt+m:more alt+i:copy-id"
        );
        assert_eq!(
            keys(page.row("38")),
            "enter:open alt+r:reply alt+c:copy-answer alt+m:more alt+i:copy-id"
        );
        assert_eq!(
            daemon.asked(),
            [Request::HistoryFeed {
                limit: Some(60),
                lane: None,
                no_threads: false,
                include_failed: true,
                include_suppressed: false,
                include_hidden: false,
                project_slug: None,
                since_ms: None,
                query: None,
            }]
        );
        window.cancel().await;
    }

    #[tokio::test]
    async fn enter_opens_the_latest_turn_in_the_app() {
        for (row, call) in [("41", "view --turn-id 43"), ("38", "view --turn-id 40")] {
            let bench = Bench::new(&format!("history-open-{row}"));
            let daemon = FakeDaemon::start(&bench);
            let (mut window, tools) = opened(&bench, &daemon).await;
            window.pick(row, "open").await;
            assert!(window.closed().await);
            tools.settle().await;
            assert_eq!(bench.calls("hey-computer"), [call]);
        }
    }

    #[tokio::test]
    async fn cancelling_asks_and_says_what_the_daemon_said() {
        let bench = Bench::new("history-cancel");
        let daemon = FakeDaemon::start(&bench);
        let (mut window, tools) = opened(&bench, &daemon).await;
        let cancel = action(window.page.row("44"), "cancel");
        assert_eq!(cancel.confirm.as_deref(), Some("Cancel it?"));
        window.pick("44", "cancel").await;
        let busy = |page: &Shown| page.row("44").state.contains(&State::Busy);
        window.until(busy).await;
        window.until(|page| page.note.is_some()).await;
        assert_eq!(window.page.note.as_deref(), Some("Cancelled"));
        assert!(!busy(&window.page));
        tools.settle().await;
        assert_eq!(bench.calls("wake"), ["now"]);
        assert_eq!(
            daemon.asked()[1..],
            [
                Request::Cancel {
                    id: Some(44),
                    keep_coding: false
                },
                daemon.asked()[0].clone()
            ]
        );

        // It had ended by itself
        daemon.answer(|request| {
            matches!(request, Request::Cancel { .. }).then_some(Reply::Cancelled { id: None })
        });
        window.pick("44", "cancel").await;
        assert_eq!(window.error().await, "Nothing to cancel");
        window.until(|page| !busy(page)).await;
        assert_eq!(bench.calls("wake").len(), 1);
        window.cancel().await;
    }

    #[tokio::test]
    async fn a_failure_leaves_the_rows_and_is_said_also_without_the_window() {
        let bench = Bench::new("history-failure");
        let daemon = FakeDaemon::start(&bench);
        let (mut window, tools) = opened(&bench, &daemon).await;
        daemon.refuse(crate::node::NOT_CONNECTED);
        window.pick("41", "cancel").await;
        assert_eq!(window.error().await, Failure::Offline.to_string());
        window
            .until(|page| page.row("41").state == [State::Urgent])
            .await;
        assert_eq!(window.page.rows.len(), 6);

        window.pick("41", "cancel").await;
        window.cancel().await;
        window.closed().await;
        tools.settle().await;
        let said = bench.calls("notify").join("\n");
        assert!(said.contains("Computer is offline"), "{said}");
    }

    #[tokio::test]
    async fn offline_is_not_empty() {
        let bench = Bench::new("history-offline");
        let daemon = FakeDaemon::start(&bench);
        daemon.stop();
        let mut window = bench.open(Page::History, &bench.tools(&daemon));
        assert_eq!(window.error().await, "Computer is not running");
        assert!(window.page.rows.is_empty() && !window.page.view.busy);
        assert_eq!(window.page.view.empty, None);
        window.cancel().await;
    }

    #[tokio::test]
    async fn without_conversations_it_leads_to_others() {
        let bench = Bench::new("history-empty");
        let daemon = FakeDaemon::start(&bench);
        daemon.answer(|request| {
            matches!(request, Request::HistoryFeed { .. }).then(|| Reply::HistoryFeed {
                now_ms: 1,
                items: vec![],
                active_threads: vec![],
            })
        });
        let (mut window, _tools) = opened(&bench, &daemon).await;
        let ask = window.page.row("ask");
        assert_eq!(
            (ask.title.as_str(), ask.hint.as_deref()),
            ("Ask Computer…", Some("No conversations yet"))
        );
        window.pick("schedules", "open").await;
        window.until(on("schedules")).await;
        assert_eq!(window.page.view.parent.as_deref(), Some("history"));
        window.back().await;
        window.until(on("history")).await;
        window.pick("ask", "open").await;
        window.until(|page| page.view.id == "ask").await;
        assert_eq!(window.page.view.parent.as_deref(), Some("history"));
        window.back().await;
        window.until(on("history")).await;
        window.cancel().await;
    }

    #[tokio::test]
    async fn the_actions_of_an_active_thread() {
        let bench = Bench::new("history-thread");
        let daemon = FakeDaemon::start(&bench);
        let (mut window, _tools) = opened(&bench, &daemon).await;
        window.pick("41", "more").await;
        window.until(on("conversation:41")).await;
        let page = &window.page;
        assert_eq!(page.view.parent.as_deref(), Some("history"));
        assert_eq!(page.view.query.as_deref(), Some(""));
        let body = page.view.body.as_ref().unwrap();
        assert_eq!(body.text.as_deref(), Some("Plan the garden"));
        assert_eq!(body.caption.as_deref(), Some("Needs your input"));
        assert_eq!(body.detail.as_deref(), Some("Raised beds or pots?"));
        assert_eq!(body.state, State::Urgent);
        let order = ["open", "reply", "steer", "cancel", "copy-prompt", "copy-id"];
        assert_eq!(page.ids(), order);
        assert_eq!(page.row("copy-id").hint.as_deref(), Some("#41"));
        assert!(page.row("cancel").actions[0].confirm.is_some());

        // Back on the list, on its row
        window.pick("cancel", "cancel").await;
        window.until(|page| page.note.is_some()).await;
        assert_eq!(window.page.view.id, "history");

        window.pick("41", "more").await;
        window.until(on("conversation:41")).await;
        window.pick("steer", "open").await;
        window.until(|page| page.view.id == "ask").await;
        assert_eq!(window.page.view.parent.as_deref(), Some("conversation:41"));
        window.back().await;
        window.until(on("conversation:41")).await;
        window.back().await;
        window.until(on("history")).await;
        assert_eq!(window.page.view.select.as_deref(), Some("41"));
        window.cancel().await;
    }

    #[tokio::test]
    async fn the_actions_of_a_conversation() {
        let bench = Bench::new("history-past");
        let daemon = FakeDaemon::start(&bench);
        let (mut window, tools) = opened(&bench, &daemon).await;
        window.pick("38", "more").await;
        window.until(on("conversation:38")).await;
        let body = window.page.view.body.as_ref().unwrap();
        assert_eq!(body.caption.as_deref(), Some("Conversation #38"));
        assert_eq!(body.detail.as_deref(), Some("Turn #40"));
        let order = [
            "open",
            "follow-up",
            "reply",
            "copy-answer",
            "copy-prompt",
            "copy-id",
        ];
        assert_eq!(window.page.ids(), order);
        window.pick("follow-up", "open").await;
        assert!(window.closed().await);
        tools.settle().await;
        assert_eq!(
            bench.calls("hey-computer"),
            ["view --turn-id 40 --focus-composer"]
        );
    }

    #[tokio::test]
    async fn whole_texts_are_copied() {
        for (row, key, copied, said) in [
            (
                "38",
                "copy-answer",
                "Rye needs more water.\n\nKnead it less.",
                "Copied answer",
            ),
            ("38", "copy-id", "#38 (turn #40)", "Copied conversation ID"),
            ("37", "copy-id", "#37", "Copied conversation ID"),
            // The daemon does not have this one, so what the list has
            (
                "41",
                "copy-prompt",
                "Plan the garden for spring",
                "Copied prompt",
            ),
        ] {
            let bench = Bench::new(&format!("history-copy-{row}-{key}"));
            let daemon = FakeDaemon::start(&bench);
            let (mut window, tools) = opened(&bench, &daemon).await;
            window.pick(row, key).await;
            assert!(window.closed().await);
            tools.settle().await;
            let notices = bench.calls("notify");
            assert_eq!(notices.len(), 1, "{notices:?}");
            // Nothing of the text, which others may see on the screen
            let whole = format!("-- Hey Computer {said}");
            assert!(notices[0].ends_with(&whole), "{notices:?}");
            assert_eq!(bench.clipboard(), copied);
        }
    }

    #[tokio::test]
    async fn a_text_that_was_not_copied_is_said_once() {
        let bench = Bench::new("history-not-copied");
        let daemon = FakeDaemon::start(&bench);
        bench.program("clipboard", "echo 'no seat' >&2; exit 1");
        let (mut window, tools) = opened(&bench, &daemon).await;
        window.pick("38", "copy-id").await;
        assert!(window.closed().await);
        tools.settle().await;
        let notices = bench.calls("notify");
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].contains("Cannot copy"), "{notices:?}");
        assert!(notices[0].contains("no seat"), "{notices:?}");
    }

    #[tokio::test]
    async fn without_the_daemon_the_prompt_of_the_list_is_copied() {
        let bench = Bench::new("history-copy-offline");
        let daemon = FakeDaemon::start(&bench);
        let (mut window, tools) = opened(&bench, &daemon).await;
        daemon.refuse(crate::node::NOT_CONNECTED);
        // The list does not have a whole answer
        window.pick("38", "copy-answer").await;
        assert_eq!(window.error().await, Failure::Offline.to_string());
        window.pick("41", "copy-prompt").await;
        assert!(window.closed().await);
        tools.settle().await;
        assert_eq!(bench.clipboard(), "Plan the garden for spring");
    }

    #[tokio::test]
    async fn no_answer_is_said_and_nothing_copied() {
        let bench = Bench::new("history-no-answer");
        let daemon = FakeDaemon::start(&bench);
        let (mut window, _tools) = opened(&bench, &daemon).await;
        window.pick("37", "copy-answer").await;
        assert_eq!(window.error().await, "No answer to copy");
        window.cancel().await;
        window.closed().await;
        assert_eq!(bench.clipboard(), "");
    }

    #[tokio::test]
    async fn a_reply_knows_its_conversation() {
        let bench = Bench::new("history-about");
        let daemon = FakeDaemon::start(&bench);
        let tools = bench.tools(&daemon);
        let (shell, _window) = bench.window();
        let (board, _news) = Board::new(&tools, &shell);
        let mut menu = History {
            board,
            parent: None,
            feed: Some(tools.daemon.history(60).await.unwrap()),
        };
        let mut about = |row, action| match menu.act(row, action) {
            Next::Open(Page::Ask(Some(about))) => {
                (about.reply_to, about.interrupt, about.context.unwrap())
            }
            _ => panic!("{action} does not ask"),
        };
        let garden = "Plan the garden".to_string();
        assert_eq!(about("41", "reply"), (Some(41), false, garden.clone()));
        assert_eq!(about("41", "steer"), (Some(41), true, garden));
        let bread = "Bread without yeast".to_string();
        assert_eq!(about("38", "reply"), (Some(40), false, bread));
    }
}
