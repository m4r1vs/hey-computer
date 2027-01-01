//! Native GTK4 desktop app (`hey-computer-viewer`).

#[path = "../viewer/mod.rs"]
mod viewer;

fn main() -> anyhow::Result<()> {
    if let Some(args) = viewer::gallery::asked_for(std::env::args()) {
        return viewer::gallery::run(args);
    }
    viewer::run()
}
