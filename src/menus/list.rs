//! What conversations, projects, schedules and coding sessions have in common: a page of rows, a
//! page of actions for each of them, and one way to load, act and say what came of it.
//!
//! - The daemon is asked in tasks, so the window always reacts. What is on the page stays when a
//!   request fails, with the error above it.
//! - Only the newest request for the list counts, an older one is given up.
//! - An action goes on without the window and then says in a notification that it failed. While it
//!   works, its row is busy; after it, the list is loaded again before its note is shown.
//! - Nothing is sent twice. A page that is sent again would take away the question that the shell
//!   asks before a deletion.

use std::collections::BTreeMap;

use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use super::daemon::Failure;
use super::shell::{FromShell, Icon, Pick, Row, Sender, Shell, State, View};
use super::text;
use super::tools::Tools;
use super::{End, Page, open};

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
    /// Whether it had a page of this menu.
    begun: bool,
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
            begun: false,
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

    /// Copies a text and closes the window, see [`Tools::copy`].
    pub fn copy(&self, text: String, said: Option<&str>) {
        self.window.close();
        self.tools.copy(text, said);
    }

    /// Changes something at the daemon, also if the window closes meanwhile.
    pub fn act(
        &mut self,
        row: &str,
        action: &str,
        job: impl Future<Output = Answer<String>> + Send + 'static,
    ) {
        self.starts(row, action);
        let (tools, window, news) = (self.tools.clone(), self.window.clone(), self.news.clone());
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
    pub fn ask(&mut self, row: &str, action: &str, job: impl Future<Output = X> + Send + 'static) {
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
        // where the text of the list is still wanted. Nor on the first page: the window was there
        // before, and has what was typed meanwhile
        let first = !std::mem::replace(&mut self.begun, true);
        let query = view.query.take().filter(|_| !first);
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
                    if let Failure::Said(_) | Failure::Unsure = failure {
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
