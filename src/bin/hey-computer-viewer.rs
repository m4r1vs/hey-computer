//! Native GTK4 + WebKitGTK 6.0 desktop app (`hey-computer-viewer`).

#[path = "../viewer/mod.rs"]
mod viewer;

fn main() -> anyhow::Result<()> {
    viewer::run()
}
