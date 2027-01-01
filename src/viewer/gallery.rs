//! The hidden page that shows [`WaveBar`] and [`FaceView`] in every state:
//! `hey-computer-viewer --look-gallery`.
//!
//! By hand it steps the time. With `--film` it opens, takes pictures at exact
//! moments of a script and quits, so that they can be laid next to those of the
//! prototype:
//!
//! ```text
//! --film "1 thinking, 3 step, 5 answer" --at 1.1,1.2,5.2 --out DIR --setup app
//! ```
//!
//! A script says what happens after how many seconds: the name of a state,
//! `step`, `voice` (somebody speaks), `level=0.8`, `line=120` or `reduced`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use gtk4::{gdk, glib, graphene, prelude::*};
use hey_computer::look::bar::{State, Tones};
use hey_computer::look::face::{Cue, Look};
use hey_computer::look::motion::smooth;
use hey_computer::look::{Mood, Rgba, turn};
use hey_computer::viewer_core::palette::resolved_material_roles;

use super::face::FaceView;
use super::palette::{detect_system_dark, load_wallpaper_palette};
use super::wave::{Fitting, Pushed, WaveBar};

const STEP: f64 = 1.0 / 120.0;

const STATES: [(&str, State); 7] = [
    ("rest", State::Rest),
    ("typing", State::Typing),
    ("listening", State::Listening),
    ("thinking", State::Thinking),
    ("question", State::Question),
    ("answer", State::Answer),
    ("stopped", State::Stopped),
];

const MOODS: [Mood; 15] = [
    Mood::Calm,
    Mood::Reading,
    Mood::Listening,
    Mood::Thinking,
    Mood::Speaking,
    Mood::Asking,
    Mood::Happy,
    Mood::Beaming,
    Mood::Surprised,
    Mood::Puzzled,
    Mood::Rueful,
    Mood::Braced,
    Mood::Offended,
    Mood::Sulking,
    Mood::Asleep,
];

#[derive(Debug, Parser)]
#[command(name = "hey-computer-viewer --look-gallery")]
struct Args {
    /// Only this bar.
    #[arg(long, value_enum)]
    setup: Option<Setup>,
    /// What it starts with.
    #[arg(long, default_value = "rest")]
    state: String,
    #[arg(long, value_enum)]
    theme: Option<Theme>,
    /// A JSON file with a color for each Material role, instead of those of the
    /// wallpaper.
    #[arg(long)]
    roles: Option<PathBuf>,
    #[arg(long, requires_all = ["at", "out", "setup"])]
    film: Option<String>,
    /// The moments of the film, in seconds.
    #[arg(long, value_delimiter = ',')]
    at: Vec<f64>,
    #[arg(long)]
    out: Option<PathBuf>,
    #[arg(long, default_value_t = 1.0)]
    scale: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Theme {
    Light,
    Dark,
}

/// Where the bar is used. The narrow one is for a look at what a phone shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Setup {
    App,
    Overlay,
    Narrow,
    /// A field with many lines.
    Tall,
}

/// The size of the page around a bar, and the bar in it.
struct Measures {
    page: [i32; 2],
    bar: [i32; 4],
    fitting: Fitting,
    button: i32,
    colored: bool,
    seed: u32,
}

impl Setup {
    const ALL: [Self; 4] = [Self::App, Self::Overlay, Self::Narrow, Self::Tall];

    fn measures(self) -> Measures {
        let app = Fitting {
            radius: 40.0,
            face: 52.0,
            seat: 68.0,
            button: 40.0,
        };
        let (page, bar, fitting, button, colored, seed) = match self {
            Self::App => ([880, 300], [60, 190, 760, 80], app, 48, false, 11),
            Self::Overlay => {
                let fitting = Fitting {
                    radius: 44.0,
                    face: 60.0,
                    seat: 84.0,
                    button: 44.0,
                };
                ([880, 300], [60, 182, 760, 88], fitting, 64, true, 7)
            }
            Self::Narrow => ([412, 300], [12, 184, 388, 80], app, 48, false, 5),
            Self::Tall => ([880, 380], [60, 140, 760, 210], app, 48, false, 3),
        };
        Measures {
            page,
            bar,
            fitting,
            button,
            colored,
            seed,
        }
    }
}

/// Something that happens to a bar.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Happening {
    State(State),
    Step,
    Voice,
    Level(f64),
    Line(f64),
    Reduced,
}

fn happening(word: &str) -> Result<Happening> {
    if let Some((_, state)) = STATES.iter().find(|(name, _)| *name == word) {
        return Ok(Happening::State(*state));
    }
    let number = |value: &str| value.parse().with_context(|| format!("{word:?}"));
    Ok(match word.split_once('=').unwrap_or((word, "")) {
        ("step", _) => Happening::Step,
        ("voice", _) => Happening::Voice,
        ("level", value) => Happening::Level(number(value)?),
        ("line", value) => Happening::Line(number(value)?),
        ("reduced", _) => Happening::Reduced,
        _ => bail!("nothing is called {word:?}"),
    })
}

/// `1 thinking, 3 step` as what happens when.
fn script(text: &str) -> Result<Vec<(f64, Happening)>> {
    let mut script: Vec<(f64, Happening)> = text
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (at, what) = part
                .split_once(' ')
                .with_context(|| format!("{part:?} needs a time and a word"))?;
            Ok((at.parse()?, happening(what.trim())?))
        })
        .collect::<Result<_>>()?;
    script.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(script)
}

/// A made-up voice: words and the silence between them.
fn voice(t: f64) -> f64 {
    let word = smooth(-0.25, 0.1, (t * 2.3 + 0.4).sin()) * smooth(0.15, 0.5, t);
    let loud = 0.5 + 0.45 * (t * 7.3).sin() * (t * 2.1 + 1.0).sin() + 0.15 * (t * 13.1).sin();
    word * loud.clamp(0.0, 1.0)
}

/// One bar on a page of its own, as it stands in a window.
struct Spot {
    page: gtk4::Fixed,
    bar: WaveBar,
    setup: Setup,
    now: Cell<f64>,
    speaks: Cell<Option<f64>>,
    level: Cell<f64>,
}

impl Spot {
    /// A `film` has no texts and cards at which the face could look.
    fn new(setup: Setup, tones: &dyn Fn(bool) -> Tones, film: bool) -> Rc<Self> {
        let measures = setup.measures();
        let [x, y, width, height] = measures.bar;
        let bar = WaveBar::new(measures.fitting, measures.seed);
        bar.set_size_request(width, height);
        bar.set_tones(tones(measures.colored));
        let page = gtk4::Fixed::new();
        page.add_css_class("page");
        page.set_size_request(measures.page[0], measures.page[1]);
        page.put(&bar, f64::from(x), f64::from(y));
        let button = gtk4::Button::from_icon_name("audio-input-microphone-symbolic");
        button.set_size_request(measures.button, measures.button);
        let pushed = Pushed::by_right_wall(&bar, &button);
        let middle = f64::from(x + width) - measures.fitting.button;
        let half = f64::from(measures.button) / 2.0;
        let low = f64::from(y + height) - measures.fitting.button - half;
        page.put(&pushed, middle - half, low);
        bar.follow(&page);
        // To the text, the question above the bar and the answer
        let size = measures.fitting.face;
        if !film {
            bar.look_at(State::Typing, Some(Look::Toward(3.0, 0.9)));
            bar.look_at(State::Question, Some(Look::At(300.0, -2.0 * size)));
            bar.look_at(State::Answer, Some(Look::At(300.0, -2.0 * size)));
        }
        Rc::new(Self {
            page,
            bar,
            setup,
            now: Cell::new(0.0),
            speaks: Cell::new(None),
            level: Cell::new(0.0),
        })
    }

    fn happen(&self, what: Happening) {
        match what {
            Happening::State(state) => {
                if state != State::Listening {
                    self.speaks.set(None);
                }
                self.bar.set_state(state);
            }
            Happening::Step => self.bar.step(),
            Happening::Voice => self.speaks.set(Some(self.now.get())),
            Happening::Level(level) => self.level.set(level),
            Happening::Line(line) => self.bar.set_line(line, line),
            Happening::Reduced => self.bar.settings().set_gtk_enable_animations(false),
        }
    }

    /// The voice at this moment.
    fn hear(&self) {
        self.bar.hear(match self.speaks.get() {
            Some(since) => voice(self.now.get() - since),
            None => self.level.get(),
        });
    }

    fn pass(&self, seconds: f64) {
        for _ in 0..(seconds / STEP).round() as usize {
            self.now.set(self.now.get() + STEP);
            if self.speaks.get().is_some() || self.level.get() > 0.0 {
                self.hear();
            }
            self.bar.pass(STEP);
        }
    }

    /// Runs the script and takes the pictures. Time passes only in here.
    fn film(
        &self,
        script: &[(f64, Happening)],
        at: &[f64],
        out: &std::path::Path,
        scale: f64,
    ) -> Result<()> {
        std::fs::create_dir_all(out)?;
        let mut script = script.iter().peekable();
        for at in at {
            while let Some((when, what)) = script.next_if(|(when, _)| when < at) {
                self.pass(when - self.now.get());
                self.happen(*what);
            }
            self.pass(at - self.now.get());
            let file = out.join(format!("{at:06.3}.png"));
            self.picture(scale)?.save_to_png(file)?;
        }
        Ok(())
    }

    fn picture(&self, scale: f64) -> Result<gdk::Texture> {
        let [width, height] = self.setup.measures().page.map(|side| side as f32);
        let scale = scale as f32;
        let snapshot = gtk4::Snapshot::new();
        snapshot.scale(scale, scale);
        let parent = self.page.parent().context("the page is not in a window")?;
        parent.snapshot_child(&self.page, &snapshot);
        let node = snapshot.to_node().context("there is nothing on the page")?;
        let renderer = self.page.native().and_then(|native| native.renderer());
        let renderer = renderer.context("the window has no renderer")?;
        let all = graphene::Rect::new(0.0, 0.0, width * scale, height * scale);
        Ok(renderer.render_texture(&node, Some(&all)))
    }
}

/// The color of each Material role by its short name.
fn roles(args: &Args, dark: bool) -> Result<HashMap<String, Rgba>> {
    let colors: HashMap<String, String> = match &args.roles {
        Some(file) => {
            let text = std::fs::read_to_string(file)
                .with_context(|| format!("reading {}", file.display()))?;
            serde_json::from_str(&text)?
        }
        None => resolved_material_roles(load_wallpaper_palette().as_ref(), dark)
            .into_iter()
            .map(|(name, color)| (name.trim_start_matches("--md-sys-color-").to_owned(), color))
            .collect(),
    };
    Ok(colors
        .into_iter()
        .filter_map(|(name, color)| Some((name, Rgba::from_hex(&color)?)))
        .collect())
}

fn style(role: &dyn Fn(&str) -> Rgba) {
    let color = |name: &str| super::paint::rgba(role(name));
    let css = format!(
        "window, .page {{ background: {}; color: {}; }}
         .page button {{ border-radius: 99px; border: none; box-shadow: none; outline: none;
           background: {}; color: {}; }}
         .moods label {{ font-size: 11px; }}",
        color("surface"),
        color("on-surface"),
        color("primary"),
        color("on-primary"),
    );
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(&css);
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

/// Everything in `args` after `--look-gallery`, or `None` when that is not asked for.
pub fn asked_for(args: impl Iterator<Item = String>) -> Option<Vec<String>> {
    let mut args = args.skip(1);
    (args.next()? == "--look-gallery").then(|| args.collect())
}

pub fn run(args: Vec<String>) -> Result<()> {
    let args = Args::parse_from(std::iter::once("look-gallery".to_owned()).chain(args));
    let film = args.film.as_deref().map(script).transpose()?;
    let first = happening(&args.state)?;
    gtk4::init()?;
    let dark = match args.theme {
        Some(theme) => theme == Theme::Dark,
        None => detect_system_dark(),
    };
    let roles = roles(&args, dark)?;
    let role = |name: &str| *roles.get(name).unwrap_or(&Rgba([1.0, 0.0, 1.0, 1.0]));
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_application_prefer_dark_theme(dark);
    }
    style(&role);
    let tones = |colored: bool| {
        if colored {
            Tones::colored(role)
        } else {
            Tones::neutral(role)
        }
    };
    let setups = args.setup.map_or(Setup::ALL.to_vec(), |setup| vec![setup]);
    let spots: Vec<Rc<Spot>> = setups
        .into_iter()
        .map(|setup| Spot::new(setup, &tones, film.is_some()))
        .collect();

    let pages = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    for spot in &spots {
        spot.page.set_halign(gtk4::Align::Start);
        pages.append(&spot.page);
    }
    let window = gtk4::Window::builder()
        .title("Look gallery")
        .default_width(900)
        .default_height(800)
        .build();
    let done = glib::MainLoop::new(None, false);
    window.connect_close_request({
        let done = done.clone();
        move |_| {
            done.quit();
            glib::Propagation::Proceed
        }
    });
    let out: Rc<RefCell<Result<()>>> = Rc::new(RefCell::new(Ok(())));
    if let Some(script) = film {
        window.set_child(Some(&pages));
        // Before it is seen, or the film would not start at 0
        spots[0].bar.by_hand();
        window.present();
        let (spot, done, out) = (spots[0].clone(), done.clone(), out.clone());
        let folder = args.out.clone().unwrap_or_default();
        // The window needs a size before there is anything to see
        glib::timeout_add_local_once(Duration::from_millis(300), move || {
            *out.borrow_mut() = spot.film(&script, &args.at, &folder, args.scale);
            done.quit();
        });
    } else {
        // Alone it is the bar and nothing else, to see what it costs
        if args.setup.is_none() {
            pages.prepend(&controls(&spots));
            pages.append(&faces(&role));
        }
        let scroll = gtk4::ScrolledWindow::builder().child(&pages).build();
        window.set_child(Some(&scroll));
        window.present();
        for spot in &spots {
            spot.happen(first);
            if first == Happening::State(State::Listening) {
                speak(spot);
            }
        }
    }
    done.run();
    out.replace(Ok(()))
}

/// What a button does to each bar.
type Press = Box<dyn Fn(&Rc<Spot>)>;

/// A voice in real time, thirty levels a second, until the bar listens no more.
fn speak(spot: &Rc<Spot>) {
    let began = glib::monotonic_time();
    spot.now.set(0.0);
    spot.speaks.set(Some(0.0));
    let spot = spot.clone();
    glib::timeout_add_local(Duration::from_millis(33), move || {
        if spot.speaks.get().is_none() {
            return glib::ControlFlow::Break;
        }
        spot.now.set((glib::monotonic_time() - began) as f64 / 1e6);
        spot.hear();
        glib::ControlFlow::Continue
    });
}

fn controls(spots: &[Rc<Spot>]) -> gtk4::Box {
    let all: Rc<[Rc<Spot>]> = spots.into();
    let by_hand = Rc::new(Cell::new(false));
    let rows = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let add = |row: &gtk4::Box, name: &str, press: Press| {
        let button = gtk4::Button::with_label(name);
        let all = all.clone();
        button.connect_clicked(move |_| all.iter().for_each(&press));
        row.append(&button);
    };
    let row = || {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        rows.append(&row);
        row
    };
    let states = row();
    for (name, state) in STATES {
        let by_hand = by_hand.clone();
        add(
            &states,
            name,
            Box::new(move |spot| {
                spot.happen(Happening::State(state));
                if state == State::Listening {
                    if by_hand.get() {
                        spot.happen(Happening::Voice);
                    } else {
                        speak(spot);
                    }
                }
            }),
        );
    }
    let more = row();
    add(&more, "Step", Box::new(|spot| spot.happen(Happening::Step)));
    for (name, cue) in [
        ("Greet", Cue::Greet),
        ("Cheer", Cue::Cheer),
        ("Nod", Cue::Nod),
        ("Nudge", Cue::Nudge),
        ("Rattle", Cue::Rattle),
        ("Close eyes", Cue::CloseEyes),
        ("Open eyes", Cue::OpenEyes),
    ] {
        add(&more, name, Box::new(move |spot| spot.bar.cue(cue)));
    }
    add(
        &more,
        "Drop in",
        Box::new(|spot| spot.bar.land(-60.0, 500.0)),
    );
    add(
        &more,
        "With and without motion",
        Box::new({
            // Once for all bars
            let last = Cell::new(Setup::Tall);
            move |spot| {
                if last.get() == spot.setup {
                    let settings = spot.bar.settings();
                    settings.set_gtk_enable_animations(!settings.is_gtk_enable_animations());
                }
            }
        }),
    );
    let time = row();
    add(
        &time,
        "Stop the time",
        Box::new({
            let by_hand = by_hand.clone();
            move |spot| {
                by_hand.set(true);
                spot.bar.by_hand();
            }
        }),
    );
    for (name, seconds) in [("1/120 s", STEP), ("0.05 s", 0.05), ("0.5 s", 0.5)] {
        let by_hand = by_hand.clone();
        add(
            &time,
            name,
            Box::new(move |spot| {
                if by_hand.get() {
                    spot.pass(seconds);
                }
            }),
        );
    }
    rows
}

/// Every mood, and the two colors of "Needs your input".
fn faces(role: &dyn Fn(&str) -> Rgba) -> gtk4::FlowBox {
    let flow = gtk4::FlowBox::builder()
        .selection_mode(gtk4::SelectionMode::None)
        .max_children_per_line(8)
        .css_classes(["moods"])
        .build();
    let add = |name: &str, view: &FaceView| {
        let cell = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        cell.append(view);
        cell.append(&gtk4::Label::new(Some(name)));
        view.follow(&cell);
        flow.append(&cell);
    };
    for (seed, mood) in (1..).zip(MOODS) {
        let view = FaceView::new(72, seed);
        view.set_colors(role("primary-container"), role("on-primary-container"));
        view.set_mood(mood);
        add(&format!("{mood:?}"), &view);
    }
    for (name, dark) in [("Needs you, light", false), ("Needs you, dark", true)] {
        let view = FaceView::new(72, 40);
        let colors = turn().needs_you.colors(dark);
        view.set_colors(colors.fill, colors.ink);
        view.set_mood(Mood::Asking);
        add(name, &view);
    }
    flow
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_is_sorted_and_says_what_it_does_not_know() {
        let read = script("3 step, 1 thinking,1.5 level=0.5").expect("a script");
        let wanted = [
            (1.0, Happening::State(State::Thinking)),
            (1.5, Happening::Level(0.5)),
            (3.0, Happening::Step),
        ];
        assert_eq!(read, wanted);
        for wrong in ["1 dance", "step", "x step", "1 level=loud"] {
            assert!(script(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn only_the_first_word_opens_the_gallery() {
        let asked = |words: &[&str]| asked_for(words.iter().map(|word| (*word).to_owned()));
        let wanted = vec!["--setup".to_owned(), "app".to_owned()];
        assert_eq!(
            asked(&["viewer", "--look-gallery", "--setup", "app"]),
            Some(wanted)
        );
        assert_eq!(asked(&["viewer", "--history"]), None);
        assert_eq!(asked(&["viewer"]), None);
    }
}
