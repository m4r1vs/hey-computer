//! The conversations, active ones first.

use super::list::{self, Answer, Board, List, Next, line, offer};
use super::shell::{Action, Body, Icon, Layout, Other, Row, Shell, State, View};
use super::subject::Subject;
use super::text::{ago, clean, fill, trunc};
use super::tools::Tools;
use super::{About, End, Page};
use crate::copy;
use crate::protocol::QuestionKind;
use crate::store::{self, HistoryActiveThread, HistoryFeed, HistoryItem, TurnOrigin, TurnStatus};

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
        TurnStatus::Queued => ("schedule", State::Other, &words.list.queued, String::new()),
        _ => {
            let doing = trunc(thread.latest_status.as_deref().unwrap_or_default(), 68);
            ("working", State::Active, &words.list.running, doing)
        }
    }
}

impl History {
    fn icon(&self, item: &HistoryItem) -> String {
        let icon = match (item.status, item.origin) {
            (TurnStatus::Failed | TurnStatus::Cancelled, _) => "failed",
            (_, TurnOrigin::Distill) => "distill",
            (_, TurnOrigin::Schedule | TurnOrigin::ScheduleScript) => "schedule",
            _ if item.schedule_name.is_some() => "schedule",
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
        let question = thread.pending_question.as_ref();
        let mut actions = vec![
            Action::new("open", &words.open),
            Action::new("reply", &words.reply).key("alt+r"),
            Action::new("copy-prompt", &words.copy).key("alt+c"),
            Action::new("cancel", &words.stop)
                .key("alt+x")
                .confirm(&copy::shared().menus.history.cancel_confirm),
            Action::new("more", &words.more).key("alt+m"),
            Action::new("copy-id", &words.copy_id).key("alt+i"),
        ];
        if question.is_some() {
            actions[0].key = Some("alt+o".to_string());
            actions.insert(0, Action::new("answer", &copy::shared().action.answer));
        }
        let keywords = [
            "active conversation thread",
            thread.status.as_str(),
            "needs input",
            &thread.profile,
            &format!("#{} #{}", thread.conversation_id, thread.id),
            &thread.request,
            thread.latest_status.as_deref().unwrap_or_default(),
            question.map_or("", |asked| &asked.question),
            // Also what is cut off below
            &thread.title,
        ]
        .join(" ");
        Row {
            subtitle: line([&detail]),
            keywords: Some(clean(&keywords)),
            state: Some(state)
                .filter(|s| *s != State::Other)
                .into_iter()
                .collect(),
            actions,
            ..Row::new(talk.conversation().to_string(), trunc(&talk.title(), 56))
        }
        .icon(icon)
        .hint(label)
    }

    fn past_row(&self, item: &HistoryItem, now_ms: i64) -> Row {
        let all = copy::shared();
        let (words, row) = (&all.menus.history, &all.menus.row);
        let talk = Talk::Past(item);
        let ended = match item.status {
            TurnStatus::Failed => &all.turn.failed,
            TurnStatus::Cancelled => &all.turn.cancelled,
            _ => "",
        };
        let turns = all.list.turns(item.turn_count);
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
            date.get(..10).unwrap_or_default(),
            &item.title,
            &item.answer_preview,
        ]
        .join(" ");
        Row {
            subtitle: line([ended, &turns, &preview]),
            keywords: Some(clean(&keywords)),
            icon: Some(Icon::named(self.icon(item))),
            actions: vec![
                Action::new("open", &row.open),
                Action::new("reply", &row.reply).key("alt+r"),
                Action::new("copy-answer", &row.copy).key("alt+c"),
                Action::new("more", &row.more).key("alt+m"),
                Action::new("copy-id", &row.copy_id).key("alt+i"),
            ],
            ..Row::new(talk.conversation().to_string(), trunc(&talk.title(), 52))
        }
        // It is not in the order of its time, so the row says why it is up there
        .hint(if item.unseen {
            all.list.unseen.clone()
        } else {
            ago(item.created_at_ms, now_ms)
        })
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

    /// What a conversation asks, with its answers. Every other one is typed.
    fn question(&self, row: &str) -> Option<(View, Vec<Row>)> {
        let talk = self.find(row)?;
        let Talk::Active(thread) = &talk else {
            return None;
        };
        let asked = thread.pending_question.as_ref()?;
        let words = &copy::shared().turn;
        let rows = match asked.kind {
            QuestionKind::YesNo => vec![Row::new("yes", &words.yes), Row::new("no", &words.no)],
            QuestionKind::Open => Vec::new(),
        };
        let view = View {
            id: format!("question:{row}"),
            parent: Some(HOME.to_string()),
            layout: if self.board.window.has_buttons() && !rows.is_empty() {
                Layout::Buttons
            } else {
                Layout::List
            },
            body: Some(Body {
                icon: Some(Icon::named("question")),
                state: State::Urgent,
                caption: Some(talk.title()),
                text: Some(asked.question.clone()),
                markdown: true,
                ..Body::default()
            }),
            other: Some(Other {
                id: "answer".to_string(),
                label: words.send_answer.clone(),
                ..Other::default()
            }),
            ..View::list("", &words.answer_hint)
        };
        Some((list::actions(view, ICON), rows))
    }

    fn answer(&mut self, row: &str, action: &str, answer: &str) {
        let Some(talk) = self.find(row) else {
            return;
        };
        let (conversation, answer) = (talk.conversation(), answer.to_string());
        let daemon = self.board.tools.daemon.clone();
        // The row says by itself that the conversation goes on
        self.board.act(row, action, async move {
            daemon.answer(conversation, answer).await?;
            Ok(String::new())
        });
    }

    fn actions(&self, row: &str) -> Option<(View, Vec<Row>)> {
        let talk = self.find(row)?;
        let words = &copy::shared().menus.history;
        let composer = &copy::shared().composer;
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
                let mut rows = vec![
                    offer("open", "window", &words.open_live, ""),
                    offer(
                        "reply",
                        "reply",
                        &copy::shared().menus.row.reply,
                        &words.reply_hint,
                    ),
                    offer("nudge", "steer", &composer.nudge_now, &composer.nudge_hint),
                    Row {
                        actions: vec![cancel],
                        ..offer("cancel", "stop", &words.cancel, "")
                    },
                ];
                if thread.pending_question.is_some() {
                    let answer = &copy::shared().action.answer;
                    rows.insert(0, offer("answer", "question", answer, ""));
                }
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
const NEW: &str = "ask";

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

    fn take(&mut self, mut feed: HistoryFeed) {
        feed.items.append(&mut feed.older_unseen);
        store::unseen_first(&mut feed.items);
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
        }
        (view, rows)
    }

    fn submenu(&self, row: &str, page: &str) -> Option<(View, Vec<Row>)> {
        match page {
            "more" => self.actions(row),
            "answer" => self.question(row),
            _ => None,
        }
    }

    fn typed(&mut self, row: &str, text: &str) {
        self.answer(row, "answer", text);
    }

    fn act(&mut self, row: &str, action: &str) -> Next {
        if row == NEW {
            return self.ask(About::default());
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
            // What the button says, as the apps do it
            "yes" => self.answer(row, action, &copy::shared().turn.yes),
            "no" => self.answer(row, action, &copy::shared().turn.no),
            "reply" => return self.ask(about),
            "nudge" => {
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
            "copy-id" => self.board.copy(number, Some(&words.copied_id)),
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
            Some(text) => self.board.copy(text, Some(said)),
            None => self.board.window.error(missing),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::daemon::Failure;
    use super::super::test::{Bench, FakeDaemon, Shown, Window};
    use super::*;
    use crate::protocol::{QuestionKind, Reply, Request};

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
        let tools = bench.tools(daemon);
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
    async fn active_ones_come_first_and_then_what_nobody_has_opened() {
        let bench = Bench::new("history-rows");
        let daemon = FakeDaemon::start(&bench);
        let (mut window, _tools) = opened(&bench, &daemon).await;
        let page = &window.page;
        assert!(!page.view.busy);
        assert_eq!(page.ids(), ["41", "44", "45", "36", "38", "37"]);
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
                    "Raised beds or pots?",
                    "Needs your input",
                    "question",
                    State::Urgent
                ),
                (
                    "Compare two lamps",
                    "Reading the second data sheet",
                    "Running",
                    "working",
                    State::Active
                ),
                ("Name five herbs", "", "Queued", "schedule", none),
                (
                    "Good morning",
                    "2 widgets",
                    "Not seen yet",
                    "schedule",
                    none
                ),
                (
                    "Bread without yeast",
                    "2 turns · Rye needs more water.",
                    "1h ago",
                    "typed",
                    none
                ),
                (
                    "Broken question",
                    "Could not answer",
                    "Yesterday",
                    "failed",
                    none
                ),
            ]
        );
        let words = page.row("41").keywords.as_deref().unwrap();
        for word in ["needs input", "active", "deep", "#41 #43", "pots"] {
            assert!(words.contains(word), "{word}: {words}");
        }
        let words = page.row("36").keywords.as_deref().unwrap();
        for word in ["#36", "schedule", "automated", "completed", "2026-12-2"] {
            assert!(words.contains(word), "{word}: {words}");
        }
        for row in ["41", "38"] {
            assert_eq!(action(page.row(row), "copy-id").label, "Copy ID");
        }
        assert_eq!(
            keys(page.row("41")),
            "enter:answer alt+o:open alt+r:reply alt+c:copy-prompt alt+x:cancel alt+m:more \
             alt+i:copy-id"
        );
        assert_eq!(action(page.row("41"), "cancel").label, "Stop");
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
        assert_eq!(cancel.confirm.as_deref(), Some("Stop it?"));
        window.pick("44", "cancel").await;
        let busy = |page: &Shown| page.row("44").state.contains(&State::Busy);
        window.until(busy).await;
        window.until(|page| page.note.is_some()).await;
        assert_eq!(window.page.note.as_deref(), Some("Stopped"));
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
        assert_eq!(window.error().await, "Nothing to stop");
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
    async fn without_conversations_it_leads_to_the_question() {
        let bench = Bench::new("history-empty");
        let daemon = FakeDaemon::start(&bench);
        daemon.answer(|request| {
            matches!(request, Request::HistoryFeed { .. }).then(|| Reply::HistoryFeed {
                now_ms: 1,
                items: vec![],
                active_threads: vec![],
                older_unseen: vec![],
            })
        });
        let (mut window, _tools) = opened(&bench, &daemon).await;
        let ask = window.page.row("ask");
        assert_eq!(
            (ask.title.as_str(), ask.hint.as_deref()),
            ("Ask Computer…", Some("No conversations yet"))
        );
        assert_eq!(window.page.rows.len(), 1);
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
        let order = [
            "answer",
            "open",
            "reply",
            "nudge",
            "cancel",
            "copy-prompt",
            "copy-id",
        ];
        assert_eq!(page.ids(), order);
        assert_eq!(page.row("copy-id").hint.as_deref(), Some("#41"));
        assert!(page.row("cancel").actions[0].confirm.is_some());

        // Back on the list, on its row
        window.pick("cancel", "cancel").await;
        window.until(|page| page.note.is_some()).await;
        assert_eq!(window.page.view.id, "history");

        window.pick("41", "more").await;
        window.until(on("conversation:41")).await;
        window.pick("nudge", "open").await;
        window.until(|page| page.view.id == "ask").await;
        assert_eq!(window.page.view.parent.as_deref(), Some("conversation:41"));
        window.back().await;
        window.until(on("conversation:41")).await;
        window.back().await;
        window.until(on("history")).await;
        assert_eq!(window.page.view.select.as_deref(), Some("41"));
        window.cancel().await;
    }

    fn asks(kind: QuestionKind) -> impl Fn(&Request) -> Option<Reply> {
        move |request| match request {
            Request::HistoryFeed { .. } => {
                let mut feed = super::super::test::made_up(request);
                let Reply::HistoryFeed { active_threads, .. } = &mut feed else {
                    unreachable!("the feed is one");
                };
                active_threads[0].pending_question.as_mut().unwrap().kind = kind;
                Some(feed)
            }
            Request::AnswerQuestion { .. } => Some(Reply::Ok {
                message: String::new(),
            }),
            _ => None,
        }
    }

    fn answered(daemon: &FakeDaemon) -> Vec<(u64, String)> {
        let asked = daemon.asked().into_iter();
        let answers = asked.filter_map(|request| match request {
            Request::AnswerQuestion {
                conversation_id,
                answer,
            } => Some((conversation_id, answer)),
            _ => None,
        });
        answers.collect()
    }

    #[tokio::test]
    async fn a_question_is_answered_with_a_button_or_with_words() {
        for (kind, ids, pick, query, sent) in [
            (QuestionKind::YesNo, vec!["yes", "no"], "no", "", "No"),
            (
                QuestionKind::YesNo,
                vec!["yes", "no"],
                "",
                "Later ",
                "Later",
            ),
            (QuestionKind::Open, vec![], "", "Pots", "Pots"),
        ] {
            let bench = Bench::new(&format!("history-question-{sent}"));
            let daemon = FakeDaemon::start(&bench);
            daemon.answer(asks(kind));
            let (mut window, _tools) = opened(&bench, &daemon).await;
            window.pick("41", "answer").await;
            let there = ids.len();
            let page = window
                .until(|page| page.view.id == "question:41" && page.rows.len() == there)
                .await;
            assert_eq!(page.ids(), ids);
            assert_eq!(page.view.parent.as_deref(), Some("history"));
            assert_eq!(page.view.placeholder.as_deref(), Some("Type your answer…"));
            assert_eq!(page.view.other.as_ref().unwrap().label, "Send answer");
            // This window did not say that it knows the other layout
            assert_eq!(page.view.layout, Layout::List);
            let body = page.view.body.as_ref().unwrap();
            assert_eq!(body.text.as_deref(), Some("Raised beds or pots?"));
            assert_eq!(body.caption.as_deref(), Some("Plan the garden"));
            window.act(pick, "", query).await;
            window.until(on("history")).await;
            assert_eq!(window.page.view.select.as_deref(), Some("41"));
            assert_eq!(answered(&daemon), [(41, sent.to_string())]);
            window.cancel().await;
        }
    }

    #[tokio::test]
    async fn an_answer_that_was_refused_leaves_the_question() {
        let bench = Bench::new("history-question-refused");
        let daemon = FakeDaemon::start(&bench);
        daemon.answer(asks(QuestionKind::YesNo));
        let (mut window, _tools) = opened(&bench, &daemon).await;
        window.pick("41", "answer").await;
        window.until(on("question:41")).await;
        daemon.refuse(crate::node::NOT_CONNECTED);
        window.pick("yes", "").await;
        assert_eq!(window.error().await, Failure::Offline.to_string());
        assert_eq!(window.page.view.id, "question:41");
        window.back().await;
        window.until(on("history")).await;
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
        assert_eq!(about("41", "nudge"), (Some(41), true, garden));
        let bread = "Bread without yeast".to_string();
        assert_eq!(about("38", "reply"), (Some(40), false, bread));
    }
}
