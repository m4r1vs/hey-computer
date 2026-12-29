//! The schedules, as cards with their next time.

use std::collections::BTreeMap;

use super::history::list::{self, Answer, Board, List, Next, line, offer};
use super::settings::ScheduleLook;
use super::shell::{Action, Icon, Layout, Row, Shell, State, View};
use super::subject::Subject;
use super::text::{clean, fill, trunc};
use super::tools::Tools;
use super::{End, Menu};
use crate::cli::ScheduleListEntry;
use crate::copy;

/// Whether the menu is built. The Home Manager module reads this line and registers it then.
pub const READY: bool = true;

/// In the field.
const ICON: &str = "clock";

pub async fn run(tools: &Tools, shell: &mut Shell, parent: Option<&str>) -> End {
    let (board, news) = Board::new(tools, shell);
    let menu = Schedules {
        board,
        parent: parent.map(str::to_string),
        found: None,
        latest: BTreeMap::new(),
    };
    list::run(menu, news, tools, shell).await
}

struct Schedules {
    board: Board<Vec<ScheduleListEntry>, Latest>,
    parent: Option<String>,
    found: Option<Vec<ScheduleListEntry>>,
    /// The latest answers of schedules, as the list of a server does not have them.
    latest: BTreeMap<String, u64>,
}

/// The turn with the latest answer of a schedule.
struct Latest {
    name: String,
    turn: Option<u64>,
}

/// The card for all of them. No schedule can have this name.
const ALL: &str = "*";

fn fails(schedule: &ScheduleListEntry) -> bool {
    let record = &schedule.record;
    record.consecutive_failures > 0 || record.last_status.as_deref() == Some("failed")
}

/// When it runs next. A paused one does not.
fn next(schedule: &ScheduleListEntry) -> &str {
    let next = [&schedule.next_run_relative, &schedule.next_run_local];
    let mut next = next.into_iter().flatten().filter(|next| !next.is_empty());
    match next.next() {
        Some(next) if schedule.record.enabled => next,
        _ => "",
    }
}

fn is_reminder(schedule: &ScheduleListEntry) -> bool {
    let (record, spec) = (&schedule.record, &schedule.record.schedule_spec);
    schedule.mode == "reminder"
        || record.max_runs == Some(1)
        || spec.starts_with("in ")
        || spec.starts_with("at ")
}

/// As a person would say it.
fn times(schedule: &ScheduleListEntry) -> &str {
    if schedule.human_schedule.is_empty() {
        &schedule.record.schedule_spec
    } else {
        &schedule.human_schedule
    }
}

impl Schedules {
    fn look(&self, schedule: &ScheduleListEntry) -> Option<&ScheduleLook> {
        self.board
            .tools
            .settings
            .schedules
            .get(&schedule.record.name)
    }

    fn title(&self, schedule: &ScheduleListEntry) -> String {
        let own = self.look(schedule).and_then(|look| look.title.as_deref());
        let title = clean(own.unwrap_or(&schedule.title));
        if title.is_empty() {
            schedule.record.name.clone()
        } else {
            title
        }
    }

    /// Without what went wrong, which only the card says.
    fn icon(&self, schedule: &ScheduleListEntry) -> &str {
        let own = self.look(schedule).and_then(|look| look.icon.as_deref());
        match own {
            _ if schedule.running => "working",
            _ if !schedule.record.enabled => "pause",
            Some(own) => own,
            None if is_reminder(schedule) => "reminder",
            None => "schedule",
        }
    }

    fn card(&self, schedule: &ScheduleListEntry) -> Row {
        let all = copy::shared();
        let words = &all.menus.schedules;
        let record = &schedule.record;
        let (failing, next, title) = (fails(schedule), next(schedule), self.title(schedule));
        let last = record.last_status.as_deref().unwrap_or_default();
        let value = if schedule.running {
            words.running.clone()
        } else if !record.enabled {
            all.schedules.paused.clone()
        } else if record.consecutive_failures > 0 {
            fill(&words.failing, "n", record.consecutive_failures)
        } else if failing {
            words.failed.clone()
        } else if !next.is_empty() {
            next.to_string()
        } else {
            words.active.clone()
        };
        let also = match last {
            _ if failing => next.to_string(),
            "" => String::new(),
            last => fill(&words.last, "status", last),
        };
        let pause = if record.enabled {
            &all.schedules.pause
        } else {
            &all.schedules.resume
        };
        let mut delete = Action::new("delete", &all.schedules.delete).key("alt+x");
        // One of the configuration would come back, which it says instead
        if !record.managed {
            delete = delete.confirm(&words.delete_confirm).danger();
        }
        let keywords = [
            record.name.as_str(),
            &title,
            &record.schedule_spec,
            times(schedule),
            if record.managed {
                "managed nixconfig config"
            } else {
                "custom agent"
            },
            &value,
            if record.enabled { "active" } else { "paused" },
            last,
            &record.profile,
            &trunc(&record.prompt, 120),
        ]
        .join(" ");
        let icon = if failing && !schedule.running {
            "failed"
        } else {
            self.icon(schedule)
        };
        Row {
            subtitle: line([times(schedule), &also]),
            value: Some(value),
            keywords: Some(clean(&keywords)),
            state: if schedule.running {
                vec![State::Active]
            } else {
                Vec::new()
            },
            actions: vec![
                Action::new("open", &all.menus.row.open),
                Action::new("run", &words.run).key("alt+r"),
                Action::new("pause", pause).key("alt+p"),
                delete,
                Action::new("more", &all.menus.row.more).key("alt+m"),
            ],
            ..Row::new(record.name.as_str(), trunc(&title, 28))
        }
        .icon(icon)
    }

    fn find(&self, name: &str) -> Option<&ScheduleListEntry> {
        let mut schedules = self.found.iter().flatten();
        schedules.find(|schedule| schedule.record.name == name)
    }
}

impl List for Schedules {
    type Found = Vec<ScheduleListEntry>;
    type Extra = Latest;

    fn board(&mut self) -> &mut Board<Self::Found, Latest> {
        &mut self.board
    }

    fn load(&self) -> impl Future<Output = Answer<Self::Found>> + Send + 'static {
        let daemon = self.board.tools.daemon.clone();
        async move { daemon.schedules().await }
    }

    fn take(&mut self, found: Self::Found) {
        self.found = Some(found);
    }

    fn page(&self) -> (View, Vec<Row>) {
        let all = copy::shared();
        let words = &all.menus.schedules;
        let busy = self.found.is_none() && self.board.loading();
        let none = self.found.as_ref().is_some_and(Vec::is_empty);
        let view = View {
            parent: self.parent.clone(),
            layout: Layout::Tiles,
            columns: 3,
            icon: Some(Icon::named(ICON)),
            busy,
            // Not `empty`, as there is a card
            text: none.then(|| all.empty.schedules.clone()),
            ..View::list(Menu::Schedules.name(), &words.placeholder)
        };
        if busy {
            // The card would be selected and stay so
            return (view, Vec::new());
        }
        let mut rows: Vec<Row> = self.found.iter().flatten().map(|s| self.card(s)).collect();
        rows.push(
            Row {
                subtitle: Some(words.all_hint.clone()),
                value: Some(words.all_value.clone()),
                keywords: Some("all schedules overview hey computer".to_string()),
                ..Row::new(ALL, words.all.as_str())
            }
            .icon("window"),
        );
        (view, rows)
    }

    fn submenu(&self, name: &str) -> Option<(View, Vec<Row>)> {
        let schedule = self.find(name)?;
        let all = copy::shared();
        let words = &all.menus.schedules;
        let (label, state) = match schedule.record.enabled {
            _ if schedule.running => (&words.running, State::Active),
            true => (&words.active, State::Other),
            false => (&all.schedules.paused, State::Other),
        };
        let subject = Subject {
            icon: self.icon(schedule).to_string(),
            state,
            title: self.title(schedule),
            label: label.clone(),
            detail: times(schedule).to_string(),
        };
        let mut rows = vec![
            offer("open", "window", &all.menus.row.open, &words.open_hint),
            offer("run", "run", &words.run, ""),
            if schedule.record.enabled {
                offer("pause", "pause", &words.pause, "")
            } else {
                offer("pause", "run", &words.resume, "")
            },
        ];
        if let Some(turn) = schedule.latest_turn_id.or(self.latest.get(name).copied()) {
            let turn = format!("#{turn}");
            rows.push(offer("latest", "conversation", &words.latest_turn, &turn));
        }
        if !schedule.record.managed {
            let delete = Action::new("delete", &words.delete);
            rows.push(Row {
                actions: vec![delete.confirm(&words.delete_confirm).danger()],
                ..offer("delete", "delete", &words.delete, "")
            });
        }
        let page = subject.page("schedule", name, Menu::Schedules.name(), &words.actions);
        Some((list::actions(page, ICON), rows))
    }

    fn act(&mut self, name: &str, action: &str) -> Next {
        if name == ALL {
            self.board.open(&["view", "--schedules"]);
            return Next::Stay;
        }
        let Some(schedule) = self.find(name) else {
            return Next::Stay;
        };
        let words = copy::shared();
        let (enabled, managed) = (schedule.record.enabled, schedule.record.managed);
        let latest = schedule.latest_turn_id.or(self.latest.get(name).copied());
        let (daemon, target) = (self.board.tools.daemon.clone(), name.to_string());
        match action {
            "run" => self.board.act(name, action, async move {
                daemon.run_schedule(&target).await?;
                Ok(words.menus.schedules.triggered.clone())
            }),
            "pause" => self.board.act(name, action, async move {
                daemon.enable_schedule(&target, !enabled).await?;
                Ok(if enabled {
                    words.schedules.paused.clone()
                } else {
                    words.schedules.resumed.clone()
                })
            }),
            "delete" if managed => {
                let why = words.schedules.managed_pause_hint.as_str();
                self.board.window.error(why);
            }
            "delete" => self.board.act(name, action, async move {
                daemon.remove_schedule(&target).await?;
                Ok(words.schedules.deleted.clone())
            }),
            "latest" => {
                let turn = latest.unwrap_or_default().to_string();
                self.board.open(&["view", "--turn-id", &turn]);
            }
            _ => self.board.open(&["view", "--schedule", name]),
        }
        Next::Stay
    }

    /// The submenu of a schedule that was paused shows how to resume it.
    fn stays(&self, action: &str) -> bool {
        action == "pause"
    }

    fn refreshes(&self) -> bool {
        true
    }

    fn opened(&mut self, name: &str) {
        if self.find(name).is_none_or(|s| s.latest_turn_id.is_some()) {
            return;
        }
        let (daemon, name) = (self.board.tools.daemon.clone(), name.to_string());
        self.board.fetch(async move {
            // Without an answer there is nothing to open, and all else is known
            let detail = daemon.schedule(&name).await.ok().flatten();
            let turn = detail.and_then(|schedule| schedule.latest_turn_id);
            Latest { name, turn }
        });
    }

    fn extra(&mut self, latest: Latest) {
        if let Some(turn) = latest.turn {
            self.latest.insert(latest.name, turn);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Page;
    use super::super::settings::Settings;
    use super::super::test::{Bench, FakeDaemon, Shown, Window};
    use super::*;
    use crate::protocol::{Reply, Request};
    use crate::store::ScheduleRecord;

    async fn opened(tools: &Tools, bench: &Bench) -> Window {
        let mut window = bench.open(Page::Schedules, tools);
        window
            .until(|page| !page.rows.is_empty() && !page.view.busy)
            .await;
        window
    }

    fn on(id: &'static str) -> impl Fn(&Shown) -> bool {
        move |page| page.view.id == id && !page.rows.is_empty()
    }

    fn icon(row: &Row) -> &str {
        row.icon.as_ref().unwrap().name.as_deref().unwrap()
    }

    /// Of a daemon with this one schedule.
    async fn card(name: &str, change: impl Fn(&mut ScheduleRecord)) -> (String, String, String) {
        let bench = Bench::new(&format!("schedules-card-{name}"));
        let daemon = FakeDaemon::start(&bench);
        let Reply::ScheduleList { mut schedules } = super::super::test::made_up(&list()) else {
            unreachable!()
        };
        schedules.truncate(1);
        let hour = 3_600_000;
        schedules[0].next_run_at = Some(crate::store::unix_timestamp_ms() + 5 * hour + 60_000);
        change(&mut schedules[0]);
        daemon.answer(move |request| {
            matches!(request, Request::ScheduleList { .. }).then(|| Reply::ScheduleList {
                schedules: schedules.clone(),
            })
        });
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        let row = window.page.rows[0].clone();
        window.cancel().await;
        window.closed().await;
        let icon = icon(&row).to_string();
        (row.value.unwrap(), row.subtitle.unwrap_or_default(), icon)
    }

    fn list() -> Request {
        Request::ScheduleList {
            include_disabled: true,
        }
    }

    #[tokio::test]
    async fn a_card_says_what_matters_most() {
        let same = |shown: (String, String, String), value: &str, below: &str, icon: &str| {
            assert_eq!(shown, (value.into(), below.into(), icon.into()));
        };
        same(
            card("next", |_| {}).await,
            "in 5h",
            "daily 08:00 · last ok",
            "schedule",
        );
        same(
            card("failing", |s| s.consecutive_failures = 3).await,
            "Failing ×3",
            "daily 08:00 · in 5h",
            "failed",
        );
        let failed = |s: &mut ScheduleRecord| s.last_status = Some("failed".to_string());
        same(
            card("failed", failed).await,
            "Failed",
            "daily 08:00 · in 5h",
            "failed",
        );
        same(
            card("paused", |s| s.enabled = false).await,
            "Paused",
            "daily 08:00 · last ok",
            "pause",
        );
        same(
            card("once", |s| {
                s.max_runs = Some(1);
                s.last_status = None;
                s.next_run_at = None;
            })
            .await,
            "Active",
            "daily 08:00",
            "reminder",
        );
    }

    #[tokio::test]
    async fn all_are_shown_and_a_card_for_the_overview() {
        let bench = Bench::new("schedules-rows");
        let daemon = FakeDaemon::start(&bench);
        daemon.answer(|request| {
            let Reply::Status(mut status) = super::super::test::made_up(request) else {
                return None;
            };
            status.running_schedules = vec![1];
            Some(Reply::Status(status))
        });
        let look = |title: &str, icon: &str| ScheduleLook {
            title: Some(title.to_string()),
            icon: Some(icon.to_string()),
        };
        let settings = Settings {
            schedules: [("water-plants".to_string(), look("Water All", "tablet"))].into(),
            ..bench.settings()
        };
        let tools = bench.tools_with(&daemon, settings, vec![], []);
        let mut window = opened(&tools, &bench).await;
        let page = &window.page;
        assert_eq!(page.ids(), ["morning-digest", "water-plants", ALL]);
        assert_eq!((page.view.layout, page.view.columns), (Layout::Tiles, 3));
        let first = page.row("morning-digest");
        assert_eq!(first.title, "Morning Brief");
        assert_eq!(first.value.as_deref(), Some("Running"));
        assert_eq!(
            (icon(first), &first.state[..]),
            ("working", &[State::Active][..])
        );
        let second = page.row("water-plants");
        assert_eq!(second.title, "Water All");
        // Two failures, but it is paused
        assert_eq!(second.value.as_deref(), Some("Paused"));
        assert_eq!(icon(second), "failed");
        let words = second.keywords.as_deref().unwrap();
        for word in ["water-plants", "custom agent", "paused", "failed"] {
            assert!(words.contains(word), "{word}: {words}");
        }
        let words = first.keywords.as_deref().unwrap();
        for word in ["managed", "active", "Say good morning", "deep", "0 8 * * *"] {
            assert!(words.contains(word), "{word}: {words}");
        }
        window.pick(ALL, "open").await;
        assert!(window.closed().await);
        tools.settle().await;
        assert_eq!(bench.calls("hey-computer"), ["view --schedules"]);
    }

    #[tokio::test]
    async fn without_schedules_the_overview_is_left() {
        let bench = Bench::new("schedules-none");
        let daemon = FakeDaemon::start(&bench);
        let tools = bench.tools(&daemon);
        daemon.refuse(crate::node::NOT_CONNECTED);
        let mut window = opened(&tools, &bench).await;
        assert_eq!(window.page.ids(), [ALL]);
        assert_eq!(window.page.view.text, None);
        assert_eq!(window.error().await, "Computer is offline");
        window.cancel().await;

        daemon.answer(|request| {
            let none = Reply::ScheduleList { schedules: vec![] };
            matches!(request, Request::ScheduleList { .. }).then_some(none)
        });
        let mut window = opened(&tools, &bench).await;
        assert_eq!(window.page.ids(), [ALL]);
        assert_eq!(
            window.page.view.text.as_deref(),
            Some("No schedules configured")
        );
        window.cancel().await;
    }

    #[tokio::test]
    async fn run_pause_and_delete_from_the_list() {
        let bench = Bench::new("schedules-actions");
        let daemon = FakeDaemon::start(&bench);
        let tools = bench.tools(&daemon);
        let mut window = opened(&tools, &bench).await;
        for (row, action, note, request) in [
            (
                "morning-digest",
                "run",
                "Triggered",
                r#"{"type":"schedule_run","target":"morning-digest"}"#,
            ),
            (
                "morning-digest",
                "pause",
                "Paused",
                r#"{"type":"schedule_set_enabled","target":"morning-digest","enabled":false}"#,
            ),
            (
                "water-plants",
                "pause",
                "Resumed",
                r#"{"type":"schedule_set_enabled","target":"water-plants","enabled":true}"#,
            ),
            (
                "water-plants",
                "delete",
                "Deleted",
                r#"{"type":"schedule_remove","target":"water-plants"}"#,
            ),
        ] {
            window.page.note = None;
            window.pick(row, action).await;
            window.until(|page| page.note.is_some()).await;
            assert_eq!(window.page.note.as_deref(), Some(note));
            let asked = daemon.asked();
            let request: Request = serde_json::from_str(request).unwrap();
            assert_eq!(asked[asked.len() - 2..], [request, list()]);
        }
        tools.settle().await;
        assert_eq!(bench.calls("wake").len(), 4);

        let delete = |page: &Shown, row: &str| {
            let mut actions = page.row(row).actions.iter();
            let delete = actions.find(|action| action.id == "delete").unwrap();
            (delete.confirm.clone(), delete.danger)
        };
        let asks = (Some("Delete it?".to_string()), true);
        assert_eq!(delete(&window.page, "water-plants"), asks);
        assert_eq!(delete(&window.page, "morning-digest"), (None, false));
        let before = daemon.asked().len();
        window.pick("morning-digest", "delete").await;
        assert_eq!(
            window.error().await,
            "Managed in config — pause instead of deleting"
        );
        assert_eq!(daemon.asked().len(), before);
        window.cancel().await;
    }

    #[tokio::test]
    async fn the_submenu_stays_after_a_pause() {
        let bench = Bench::new("schedules-submenu");
        let daemon = FakeDaemon::start(&bench);
        let paused = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let now = paused.clone();
        daemon.answer(move |request| {
            use std::sync::atomic::Ordering::SeqCst;
            if let Request::ScheduleSetEnabled { enabled, .. } = request {
                now.store(!enabled, SeqCst);
            }
            let mut reply = super::super::test::made_up(request);
            if let Reply::ScheduleList { schedules } = &mut reply {
                schedules[0].enabled = !now.load(SeqCst);
            }
            Some(reply)
        });
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        window.pick("morning-digest", "more").await;
        // The latest turn is asked for and comes later
        window
            .until(|page| page.rows.iter().any(|row| row.id == "latest"))
            .await;
        let page = &window.page;
        assert_eq!(page.view.id, "schedule:morning-digest");
        assert_eq!(page.ids(), ["open", "run", "pause", "latest"]);
        assert_eq!(page.row("latest").hint.as_deref(), Some("#36"));
        let body = page.view.body.clone().unwrap();
        assert_eq!(body.text.as_deref(), Some("Morning Brief"));
        assert_eq!(body.caption.as_deref(), Some("Active"));
        assert_eq!(body.detail.as_deref(), Some("daily 08:00"));

        window.pick("pause", "open").await;
        window.until(|page| page.note.is_some()).await;
        let page = &window.page;
        assert_eq!(page.view.id, "schedule:morning-digest");
        assert_eq!(page.row("pause").title, "Resume Schedule");
        let body = page.view.body.as_ref().unwrap();
        assert_eq!(body.caption.as_deref(), Some("Paused"));
        assert!(paused.load(std::sync::atomic::Ordering::SeqCst));

        window.back().await;
        window.until(on("schedules")).await;
        assert_eq!(window.page.view.select.as_deref(), Some("morning-digest"));
        window.cancel().await;
    }

    #[tokio::test]
    async fn the_latest_turn_opens_through_a_node() {
        let bench = Bench::new("schedules-latest");
        let mut daemon = FakeDaemon::start(&bench);
        daemon.node = true;
        let tools = bench.tools(&daemon);
        let mut window = opened(&tools, &bench).await;
        window.pick("morning-digest", "more").await;
        window
            .until(|page| page.rows.iter().any(|row| row.id == "latest"))
            .await;
        window.pick("latest", "open").await;
        assert!(window.closed().await);
        tools.settle().await;
        assert_eq!(bench.calls("hey-computer"), ["view --turn-id 36"]);
    }

    #[tokio::test]
    async fn deleting_from_the_submenu_leaves_it_only_if_it_worked() {
        let bench = Bench::new("schedules-delete");
        let daemon = FakeDaemon::start(&bench);
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        window.pick("water-plants", "more").await;
        window.until(on("schedule:water-plants")).await;
        let delete = &window.page.row("delete").actions[0];
        assert!(delete.danger && delete.confirm.is_some());
        daemon.answer(|request| {
            matches!(request, Request::ScheduleRemove { .. }).then(|| Reply::Error {
                message: "it runs right now".to_string(),
            })
        });
        window.pick("delete", "delete").await;
        assert_eq!(window.error().await, "it runs right now");
        assert_eq!(window.page.view.id, "schedule:water-plants");
        window
            .until(|page| page.row("delete").state.is_empty())
            .await;

        daemon.answer(|request| {
            let mut reply = super::super::test::made_up(request);
            if let Reply::ScheduleList { schedules } = &mut reply {
                schedules.truncate(1);
            }
            Some(reply)
        });
        window.pick("delete", "delete").await;
        window.until(|page| page.note.is_some()).await;
        assert_eq!(window.page.note.as_deref(), Some("Deleted"));
        assert_eq!(window.page.view.id, "schedules");
        assert_eq!(window.page.ids(), ["morning-digest", ALL]);
        window.cancel().await;
    }

    #[tokio::test]
    async fn enter_opens_the_schedule() {
        let bench = Bench::new("schedules-open");
        let daemon = FakeDaemon::start(&bench);
        let tools = bench.tools(&daemon);
        let mut window = opened(&tools, &bench).await;
        window.pick("water-plants", "open").await;
        assert!(window.closed().await);
        tools.settle().await;
        assert_eq!(
            bench.calls("hey-computer"),
            ["view --schedule water-plants"]
        );
    }
}
