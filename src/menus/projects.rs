//! The projects of the vault: those that are worked on, then all others.

use std::path::Path;

use super::history::list::{self, Answer, Board, List, Next, offer};
use super::shell::{Action, Icon, Row, Shell, State, View};
use super::subject::Subject;
use super::text::{clean, fill, join, trunc};
use super::tools::Tools;
use super::{About, End, Page};
use crate::cli::ProjectListItem;
use crate::copy;
use crate::projects::ProjectStatus;

/// Whether the menu is built. The Home Manager module reads this line and registers it then.
pub const READY: bool = true;

/// In the field.
const ICON: &str = "folder";

/// Obsidian can be on another workspace.
const OPENED: &str = "Opened in Obsidian: {title}";

pub async fn run(tools: &Tools, shell: &mut Shell, parent: Option<&str>) -> End {
    let (board, news) = Board::new(tools, shell);
    let menu = Projects {
        board,
        parent: parent.map(str::to_string),
        found: None,
    };
    list::run(menu, news, tools, shell).await
}

struct Projects {
    board: Board<Found, ()>,
    parent: Option<String>,
    found: Option<Found>,
}

struct Found {
    projects: Vec<ProjectListItem>,
    /// Whether the notes are on this machine. Nothing can change them from another one.
    here: bool,
}

const HOME: &str = "projects";
const STATUSES: [ProjectStatus; 4] = [
    ProjectStatus::Planning,
    ProjectStatus::Active,
    ProjectStatus::Done,
    ProjectStatus::Archived,
];

fn is_current(status: ProjectStatus) -> bool {
    matches!(status, ProjectStatus::Active | ProjectStatus::Planning)
}

fn icon(status: ProjectStatus) -> &'static str {
    match status {
        ProjectStatus::Active => "active",
        ProjectStatus::Planning => "planning",
        ProjectStatus::Done => "check",
        ProjectStatus::Archived => "archived",
    }
}

/// The status, and what to choose to get it.
fn words(status: ProjectStatus) -> (&'static str, &'static str) {
    let words = &copy::shared().menus.projects;
    match status {
        ProjectStatus::Active => (&words.active, &words.set_active),
        ProjectStatus::Planning => (&words.planning, &words.set_planning),
        ProjectStatus::Done => (&words.done, &words.set_done),
        ProjectStatus::Archived => (&words.archived, &words.set_archived),
    }
}

fn title(project: &ProjectListItem) -> String {
    let title = clean(&project.summary.title);
    if title.is_empty() {
        clean(&project.summary.slug)
    } else {
        title
    }
}

/// Where it is worked on: a repository, a directory, or else what it is about.
fn place(project: &ProjectListItem) -> String {
    let project = &project.summary;
    if let Some(repo) = project.repos.first().filter(|repo| !repo.is_empty()) {
        let path = repo.split_once("://").map_or(repo.as_str(), |(_, rest)| {
            rest.split_once('/').map_or(rest, |(_, path)| path)
        });
        return clean(path.strip_suffix(".git").unwrap_or(path));
    }
    if let Some(path) = project.paths.first() {
        let last = path.trim_end_matches('/').rsplit('/').next();
        if let Some(last) = last.filter(|last| !last.is_empty()) {
            return clean(last);
        }
    }
    let tags = project.tags.iter().take(2).map(|tag| format!("#{tag}"));
    clean(&tags.collect::<Vec<_>>().join(" "))
}

/// A link to a note, which Obsidian names without its ending.
fn link(vault: &Path, note: &str) -> Option<String> {
    let vault = vault.file_name()?.to_str()?;
    let note = note.strip_suffix(".md").unwrap_or(note);
    if note.is_empty() {
        return None;
    }
    let escape = |text: &str, keep: &[u8]| {
        let mut out = String::with_capacity(text.len());
        for byte in text.bytes() {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) || keep.contains(&byte) {
                out.push(byte.into());
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
        out
    };
    let (vault, note) = (escape(vault, b""), escape(note, b"/"));
    Some(format!("obsidian://open?vault={vault}&file={note}"))
}

impl Projects {
    fn find(&self, slug: &str) -> Option<(&ProjectListItem, bool)> {
        let found = self.found.as_ref()?;
        let mut projects = found.projects.iter();
        let project = projects.find(|project| project.summary.slug == slug)?;
        Some((project, found.here))
    }

    /// Whether links to notes can be opened.
    fn has_notes(&self) -> bool {
        let settings = &self.board.tools.settings;
        settings.open.is_some() && settings.vault.is_some()
    }

    fn row(&self, project: &ProjectListItem, here: bool) -> Row {
        let all = &copy::shared().menus;
        let (words, short) = (&all.projects, &all.row);
        let ProjectListItem { summary, agent } = project;
        let mut actions = vec![
            Action::new("open", &short.open),
            Action::new("ask", &short.ask).key("alt+r"),
        ];
        if self.has_notes() {
            actions.push(Action::new("note", &words.note).key("alt+o"));
        }
        if here {
            let label = if summary.pinned {
                &words.unpin
            } else {
                &words.pin
            };
            actions.push(Action::new("pin", label).key("alt+p"));
        }
        actions.push(Action::new("more", &short.more).key("alt+m"));
        // The title as well, as it is cut off below
        let mut keywords = vec![
            summary.slug.as_str(),
            summary.status.as_str(),
            summary.title.as_str(),
        ];
        if summary.pinned {
            keywords.push("pinned");
        }
        for more in [
            &summary.tags,
            &summary.repos,
            &summary.paths,
            &summary.aliases,
            &summary.linear_project,
            &agent.routing_tags,
        ] {
            keywords.extend(more.iter().map(String::as_str));
        }
        keywords.extend(agent.preferred_cli.as_deref());
        let section = if is_current(summary.status) {
            &words.active
        } else {
            &words.other
        };
        Row {
            keywords: Some(clean(&keywords.join(" "))),
            state: if summary.pinned {
                vec![State::Pinned]
            } else {
                Vec::new()
            },
            section: Some(section.clone()),
            actions,
            ..Row::new(summary.slug.as_str(), trunc(&title(project), 48))
        }
        .icon(icon(summary.status))
        .hint(join([self::words(summary.status).0, &place(project)]))
    }

    /// Changes the note of a project.
    fn change(&mut self, slug: &str, action: &str, status: Option<ProjectStatus>) {
        let Some((project, true)) = self.find(slug) else {
            return;
        };
        let pinned = match status {
            Some(_) => None,
            None => Some(!project.summary.pinned),
        };
        let title = title(project);
        let (daemon, slug) = (self.board.tools.daemon.clone(), slug.to_string());
        self.board.act(&slug.clone(), action, async move {
            let changed = daemon.set_project(&slug, status, pinned).await?;
            let words = &copy::shared().menus.projects;
            Ok(match (status, changed.pinned) {
                (Some(_), _) => join([&title, self::words(changed.status).0]),
                (None, true) => words.pinned.clone(),
                (None, false) => words.unpinned.clone(),
            })
        });
    }
}

impl List for Projects {
    type Found = Found;
    type Extra = ();

    fn board(&mut self) -> &mut Board<Found, ()> {
        &mut self.board
    }

    fn load(&self) -> impl Future<Output = Answer<Found>> + Send + 'static {
        let daemon = self.board.tools.daemon.clone();
        async move {
            let projects = daemon.projects().await?;
            let here = !daemon.is_remote();
            Ok(Found { projects, here })
        }
    }

    fn take(&mut self, mut found: Found) {
        found.projects.sort_by_cached_key(|project| {
            let summary = &project.summary;
            let status = match summary.status {
                ProjectStatus::Active => 0,
                ProjectStatus::Planning => 1,
                ProjectStatus::Done => 2,
                ProjectStatus::Archived => 3,
            };
            let other = !is_current(summary.status);
            (
                other,
                !summary.pinned,
                status,
                title(project).to_lowercase(),
            )
        });
        self.found = Some(found);
    }

    fn page(&self) -> (View, Vec<Row>) {
        let words = copy::shared();
        let hint = &words.menus.projects.empty_hint;
        let view = View {
            parent: self.parent.clone(),
            columns: 2,
            icon: Some(Icon::named(ICON)),
            busy: self.found.is_none() && self.board.loading(),
            empty: self
                .found
                .as_ref()
                .map(|_| format!("{}\n{hint}", words.empty.projects)),
            ..View::list(HOME, &words.menus.projects.placeholder)
        };
        let Some(found) = &self.found else {
            return (view, Vec::new());
        };
        let rows = found.projects.iter().map(|p| self.row(p, found.here));
        (view, rows.collect())
    }

    fn submenu(&self, slug: &str) -> Option<(View, Vec<Row>)> {
        let (project, here) = self.find(slug)?;
        let summary = &project.summary;
        let all = &copy::shared().menus;
        let words = &all.projects;
        let subject = Subject {
            icon: icon(summary.status).to_string(),
            state: match summary.status {
                ProjectStatus::Active => State::Active,
                _ => State::Other,
            },
            title: title(project),
            label: self::words(summary.status).0.to_string(),
            detail: summary.slug.clone(),
        };
        let mut rows = vec![
            offer("open", "window", &all.row.open, ""),
            offer("ask", "ask", &words.ask, ""),
        ];
        if self.has_notes() {
            rows.push(offer("note", "note", &words.open_note, ""));
        }
        if here {
            rows.push(if summary.pinned {
                offer("pin", "unpin", &words.unpin, "")
            } else {
                offer("pin", "pin", &words.pin, "")
            });
            let others = STATUSES.into_iter().filter(|s| *s != summary.status);
            rows.extend(others.map(|s| offer(s.as_str(), icon(s), self::words(s).1, "")));
        }
        let page = subject.page("project", slug, HOME, &words.actions);
        Some((list::actions(page, ICON), rows))
    }

    fn act(&mut self, slug: &str, action: &str) -> Next {
        let Some((project, _)) = self.find(slug) else {
            return Next::Stay;
        };
        match action {
            "ask" => {
                return Next::Open(Page::Ask(Some(About {
                    project: Some(slug.to_string()),
                    ..About::default()
                })));
            }
            "note" => {
                let settings = &self.board.tools.settings;
                let link = settings
                    .vault
                    .as_deref()
                    .and_then(|vault| link(vault, &project.summary.hub_rel_path));
                match (&settings.open, link) {
                    (Some(open), Some(link)) => {
                        let command = vec![open.into(), link.into()];
                        self.board.tools.open_program(&self.board.window, command);
                        // Else it did not start, and the window says so
                        if !self.board.window.is_open() {
                            self.board.tell(fill(OPENED, "title", title(project)));
                        }
                    }
                    _ => {
                        let words = &copy::shared().menus.projects;
                        self.board.window.error(words.no_note.as_str());
                    }
                }
            }
            "pin" => self.change(slug, action, None),
            _ => match ProjectStatus::parse(action) {
                Some(status) => self.change(slug, action, Some(status)),
                None => self.board.open(&["view", "--project", slug]),
            },
        }
        Next::Stay
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::super::daemon::Daemon;
    use super::super::settings::Settings;
    use super::super::test::{Bench, FakeDaemon, Shown, Window};
    use super::*;
    use crate::projects::ProjectSummary;
    use crate::protocol::{Reply, Request};

    async fn opened(tools: &Tools, bench: &Bench) -> Window {
        let mut window = bench.open(Page::Projects, tools);
        window
            .until(|page| !page.rows.is_empty() && !page.view.busy)
            .await;
        window
    }

    fn summary(slug: &str, status: ProjectStatus, pinned: bool) -> ProjectSummary {
        let empty = r#"{"slug":"","title":"","status":"active","pinned":false,"hub_path":"","hub_rel_path":"","project_dir":"","project_dir_rel":"","linear_project":[],"linear_issues":[],"repos":[],"paths":[],"expanded_paths":[],"tags":[],"aliases":[],"fingerprint":[0,0],"mtime_ms":0}"#;
        ProjectSummary {
            slug: slug.to_string(),
            title: slug.to_uppercase(),
            status,
            pinned,
            ..serde_json::from_str(empty).unwrap()
        }
    }

    /// Notes that can be changed, and a daemon that reads them.
    fn vault(bench: &Bench, daemon: &FakeDaemon) -> (Tools, PathBuf) {
        let vault = bench.dir().join("vault");
        std::fs::create_dir_all(vault.join("Projects")).unwrap();
        for (slug, status) in [("bread", "planning"), ("garden", "active")] {
            let text = format!("---\ntype: project\nslug: {slug}\nstatus: {status}\n---\n\nText\n");
            std::fs::write(vault.join(format!("Projects/{slug}.md")), text).unwrap();
        }
        let mut config = bench.config();
        config.instructions.vault.clone_from(&vault);
        let config = std::sync::Arc::new(config);
        let reader = config.clone();
        daemon.answer(move |request| {
            matches!(request, Request::ProjectsList { .. }).then(|| Reply::ProjectsList {
                projects: crate::projects::list_projects(&reader, &reader.state_dir().unwrap())
                    .unwrap(),
            })
        });
        let transport = Daemon::at(config.clone(), daemon.transport(), daemon.limit);
        let tools = Tools::new(bench.settings(), config, transport, vec![], []);
        (tools, vault)
    }

    #[tokio::test]
    async fn current_ones_come_first_and_pinned_ones_on_top() {
        let bench = Bench::new("projects-order");
        let daemon = FakeDaemon::start(&bench);
        daemon.answer(|request| {
            use ProjectStatus::*;
            matches!(request, Request::ProjectsList { .. }).then(|| Reply::ProjectsList {
                projects: vec![
                    summary("old", Archived, false),
                    summary("done", Done, false),
                    summary("done-pinned", Done, true),
                    summary("plan", Planning, false),
                    summary("b", Active, false),
                    summary("a", Active, false),
                    summary("plan-pinned", Planning, true),
                ],
            })
        });
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        let shown: Vec<_> = window
            .page
            .rows
            .iter()
            .map(|row| {
                let icon = row.icon.as_ref().unwrap().name.as_deref().unwrap();
                (row.section.as_deref().unwrap(), row.id.as_str(), icon)
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("Active", "plan-pinned", "planning"),
                ("Active", "a", "active"),
                ("Active", "b", "active"),
                ("Active", "plan", "planning"),
                ("Other", "done-pinned", "check"),
                ("Other", "done", "check"),
                ("Other", "old", "archived"),
            ]
        );
        assert_eq!(window.page.row("plan-pinned").state, [State::Pinned]);
        window.cancel().await;
    }

    #[tokio::test]
    async fn a_project_says_where_it_is_worked_on() {
        let bench = Bench::new("projects-rows");
        let daemon = FakeDaemon::start(&bench);
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        let page = &window.page;
        assert_eq!(page.ids(), ["garden", "bread", "old-shed"]);
        assert_eq!(page.view.columns, 2);
        let hint = |row: &str| page.row(row).hint.as_deref().unwrap();
        assert_eq!(hint("garden"), "Active · me/garden");
        assert_eq!(hint("bread"), "Planning · #kitchen");
        assert_eq!(hint("old-shed"), "Archived");
        let words = page.row("garden").keywords.as_deref().unwrap();
        for word in ["garden", "pinned", "plants", "example.com", "Backyard"] {
            assert!(words.contains(word), "{word}: {words}");
        }
        window.cancel().await;

        let mut project = ProjectListItem {
            summary: summary("x", ProjectStatus::Active, false),
            agent: Default::default(),
        };
        project.summary.paths = vec!["~/work/shed/".to_string()];
        project.summary.tags = ["a", "b", "c"].map(str::to_string).to_vec();
        assert_eq!(place(&project), "shed");
        project.summary.paths.clear();
        assert_eq!(place(&project), "#a #b");
        project.summary.title.clear();
        assert_eq!(title(&project), "x");
    }

    #[tokio::test]
    async fn the_end_of_a_long_title_is_found() {
        let bench = Bench::new("projects-long");
        let daemon = FakeDaemon::start(&bench);
        daemon.answer(|request| {
            let mut long = summary("long", ProjectStatus::Active, false);
            long.title =
                "Letters to the editor of a magazine that nobody has printed for years".into();
            matches!(request, Request::ProjectsList { .. }).then(|| Reply::ProjectsList {
                projects: vec![long],
            })
        });
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        let row = window.page.row("long");
        assert!(row.title.ends_with('…') && !row.title.contains("printed"));
        assert!(row.keywords.as_deref().unwrap().contains("printed"));
        window.cancel().await;
    }

    #[test]
    fn a_link_to_a_note_has_no_ending() {
        let vault = Path::new("/home/me/My Vault");
        assert_eq!(
            link(vault, "Projects/Käse & Brot.md").as_deref(),
            Some("obsidian://open?vault=My%20Vault&file=Projects/K%C3%A4se%20%26%20Brot")
        );
        assert_eq!(link(vault, ""), None);
    }

    #[tokio::test]
    async fn it_opens_the_app_and_the_note() {
        for (action, program, call, said) in [
            ("open", "hey-computer", "view --project garden", None),
            (
                "note",
                "open",
                "obsidian://open?vault=Vault&file=Projects/Garden",
                Some("-- Hey Computer Opened in Obsidian: Garden"),
            ),
        ] {
            let bench = Bench::new(&format!("projects-{action}"));
            let daemon = FakeDaemon::start(&bench);
            let tools = bench.tools(&daemon);
            let mut window = opened(&tools, &bench).await;
            window.pick("garden", action).await;
            assert!(window.closed().await);
            tools.settle().await;
            assert_eq!(bench.calls(program), [call]);
            let notices = bench.calls("notify");
            assert_eq!(notices.len(), said.iter().len(), "{notices:?}");
            assert!(
                notices
                    .iter()
                    .zip(said)
                    .all(|(is, said)| is.ends_with(said)),
                "{notices:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_note_that_could_not_be_opened_is_not_said_to_be() {
        let bench = Bench::new("projects-no-opener");
        let daemon = FakeDaemon::start(&bench);
        let settings = Settings {
            open: Some(bench.dir().join("nothing")),
            ..bench.settings()
        };
        let tools = bench.tools_with(&daemon, settings, vec![], []);
        let mut window = opened(&tools, &bench).await;
        window.pick("garden", "note").await;
        assert!(window.error().await.contains("could not be opened"));
        window.cancel().await;
        tools.settle().await;
        assert!(bench.calls("notify").is_empty());
    }

    #[tokio::test]
    async fn a_note_without_a_vault_is_not_offered() {
        let bench = Bench::new("projects-no-vault");
        let daemon = FakeDaemon::start(&bench);
        let settings = Settings {
            vault: None,
            ..bench.settings()
        };
        let tools = bench.tools_with(&daemon, settings, vec![], []);
        let mut window = opened(&tools, &bench).await;
        let offers = |row: &Row| row.actions.iter().any(|action| action.id == "note");
        assert!(!offers(window.page.row("garden")));
        window.pick("garden", "more").await;
        window
            .until(|page| page.view.id == "project:garden" && !page.rows.is_empty())
            .await;
        assert!(!window.page.ids().contains(&"note"));
        window.cancel().await;
    }

    #[tokio::test]
    async fn a_pin_moves_the_project_and_keeps_it_selected() {
        let bench = Bench::new("projects-pin");
        let daemon = FakeDaemon::start(&bench);
        let (tools, vault) = vault(&bench, &daemon);
        let mut window = opened(&tools, &bench).await;
        assert_eq!(window.page.ids(), ["garden", "bread"]);
        window.pick("bread", "pin").await;
        window.until(|page| page.note.is_some()).await;
        assert_eq!(window.page.note.as_deref(), Some("Pinned"));
        assert_eq!(window.page.ids(), ["bread", "garden"]);
        assert_eq!(window.page.row("bread").state, [State::Pinned]);
        let note = std::fs::read_to_string(vault.join("Projects/bread.md")).unwrap();
        assert!(note.contains("pinned: true"), "{note}");

        // The same from its submenu, which leads back to it
        window.pick("bread", "more").await;
        window
            .until(|page| page.view.id == "project:bread" && !page.rows.is_empty())
            .await;
        assert_eq!(window.page.row("pin").title, "Unpin Project");
        window.pick("pin", "open").await;
        window.until(|page| page.view.id == "projects").await;
        assert_eq!(window.page.view.select.as_deref(), Some("bread"));
        window.until(|page| page.note.is_some()).await;
        assert_eq!(window.page.note.as_deref(), Some("Unpinned"));
        window.cancel().await;
        tools.settle().await;
        assert_eq!(bench.calls("wake").len(), 2);
    }

    #[tokio::test]
    async fn a_status_is_set() {
        let bench = Bench::new("projects-status");
        let daemon = FakeDaemon::start(&bench);
        let (tools, vault) = vault(&bench, &daemon);
        let mut window = opened(&tools, &bench).await;
        window.pick("garden", "more").await;
        let page = window
            .until(|page| page.view.id == "project:garden" && !page.rows.is_empty())
            .await;
        let order = ["open", "ask", "note", "pin", "planning", "done", "archived"];
        assert_eq!(page.ids(), order);
        let body = page.view.body.as_ref().unwrap();
        assert_eq!(body.state, State::Active);
        assert_eq!(
            (body.caption.as_deref(), body.detail.as_deref()),
            (Some("Active"), Some("garden"))
        );
        window.pick("done", "open").await;
        window.until(|page| page.note.is_some()).await;
        assert_eq!(window.page.note.as_deref(), Some("garden · Done"));
        assert_eq!(window.page.row("garden").section.as_deref(), Some("Other"));
        let note = std::fs::read_to_string(vault.join("Projects/garden.md")).unwrap();
        assert!(note.contains("status: done"), "{note}");

        std::fs::remove_file(vault.join("Projects/garden.md")).unwrap();
        window.pick("garden", "pin").await;
        let error = window.error().await;
        assert!(error.contains("garden"), "{error}");
        window.cancel().await;
    }

    /// Its notes are with the server, and there is no request to change them.
    #[tokio::test]
    async fn through_a_node_nothing_can_be_changed() {
        let bench = Bench::new("projects-node");
        let mut daemon = FakeDaemon::start(&bench);
        daemon.node = true;
        let mut window = opened(&bench.tools(&daemon), &bench).await;
        let changes = |page: &Shown| {
            let rows = page.rows.iter().map(|row| row.id.as_str());
            let actions = page.rows.iter().flat_map(|row| &row.actions);
            let mut all = rows.chain(actions.map(|action| action.id.as_str()));
            all.any(|id| ["pin", "done", "planning"].contains(&id))
        };
        assert!(!changes(&window.page));
        window.pick("garden", "more").await;
        window
            .until(|page| page.view.id == "project:garden" && !page.rows.is_empty())
            .await;
        assert!(!changes(&window.page));
        assert_eq!(window.page.ids(), ["open", "ask", "note"]);
        window.pick("ask", "open").await;
        window.until(|page| page.view.id == "ask").await;
        assert_eq!(window.page.view.parent.as_deref(), Some("project:garden"));
        window.cancel().await;
    }

    #[tokio::test]
    async fn no_projects_is_said_only_if_there_are_none() {
        let bench = Bench::new("projects-none");
        let daemon = FakeDaemon::start(&bench);
        daemon.refuse("the index is broken");
        let tools = bench.tools(&daemon);
        let mut window = bench.open(Page::Projects, &tools);
        assert_eq!(window.error().await, "the index is broken");
        assert_eq!(window.page.view.empty, None);
        window.cancel().await;

        daemon.answer(|_| Some(Reply::ProjectsList { projects: vec![] }));
        let mut window = bench.open(Page::Projects, &tools);
        window.until(|page| page.view.empty.is_some()).await;
        assert_eq!(
            window.page.view.empty.as_deref(),
            Some("No projects found\nA project is a note in Obsidian with type: project")
        );
        window.cancel().await;
    }

    #[tokio::test]
    async fn a_question_is_about_the_project() {
        let bench = Bench::new("projects-about");
        let daemon = FakeDaemon::start(&bench);
        let tools = bench.tools(&daemon);
        let (shell, _window) = bench.window();
        let (board, _news) = Board::new(&tools, &shell);
        let mut menu = Projects {
            board,
            parent: None,
            found: Some(Found {
                projects: tools.daemon.projects().await.unwrap(),
                here: true,
            }),
        };
        let about = About {
            project: Some("bread".to_string()),
            ..About::default()
        };
        match menu.act("bread", "ask") {
            Next::Open(page) => assert_eq!(page, Page::Ask(Some(about))),
            _ => panic!("it does not ask"),
        }
    }
}
