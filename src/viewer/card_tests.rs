//! The cards of `assets/widgets.js` (`HCCards`) against the fixtures that every
//! host is held to, in JavaScriptCore and without a page: `card_dom.js` stands
//! in for one. What only a page can show (focus, layout, looks) is looked at
//! with `hey-computer debug widget-gallery`.

use std::path::Path;

use serde_json::{Map, Value};

#[test]
fn cards_agree_with_the_shared_fixtures() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/widgets");
    let mut fixtures = Map::new();
    for group in ["expand", "authored", "tolerant"] {
        for entry in std::fs::read_dir(root.join(group)).expect("the fixtures") {
            let path = entry.expect("an entry").path();
            let stem = path.file_stem().expect("a name").to_string_lossy();
            let text = std::fs::read_to_string(&path).expect("a fixture");
            fixtures.insert(
                format!("{group}/{stem}"),
                serde_json::from_str(&text).expect("JSON"),
            );
        }
    }
    assert!(fixtures.len() > 20, "{} fixtures", fixtures.len());

    let ctx = webkit6::javascriptcore::Context::new();
    let run = |name: &str, code: &str| {
        let value = ctx.evaluate(code);
        let failed = ctx.exception().map(|e| e.report());
        assert!(failed.is_none(), "{name}: {failed:?}");
        value
    };
    let copy = Value::from(include_str!("../../assets/copy.json"));
    run("copy", &format!("const COPY_JSON = {copy};"));
    let code = Value::from(include_str!("../../assets/code.json"));
    run("code", &format!("const CODE_JSON = {code};"));
    let css = Value::from(include_str!("../../assets/viewer.css"));
    run("css", &format!("const CARD_CSS = {css};"));
    run("card_dom.js", include_str!("card_dom.js"));
    run("widgets.js", include_str!("../../assets/widgets.js"));
    run("card_tests.js", include_str!("card_tests.js"));
    let wrong = run(
        "the tests",
        &format!("runCardTests({}).join('\\n')", Value::Object(fixtures)),
    )
    .expect("a list")
    .to_str();
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn cards_put_no_markup_into_the_page() {
    let script = include_str!("../../assets/widgets.js");
    let cards = &script[script
        .find("const MAX_NODES")
        .expect("the start of the cards")..];
    assert!(cards.contains("window.HCCards = {"));
    for way in [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "DOMParser",
        "eval(",
    ] {
        assert!(!cards.contains(way), "{way}");
    }
}
