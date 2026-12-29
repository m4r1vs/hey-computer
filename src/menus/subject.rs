//! What a submenu is about, in the block above its actions: icon and state, the title, below it a
//! label and a quiet detail.

use super::shell::{Accent, Body, Icon, Search, Sort, State, View};
use super::text::{clean, trunc};

/// More than this would push the actions out of sight.
const MAX_TITLE: usize = 120;

#[derive(Debug, Clone, Default)]
pub struct Subject {
    /// Name of an icon of the shell.
    pub icon: String,
    /// `Active` is Computer at work, `Urgent` waits for the user.
    pub state: State,
    pub title: String,
    pub label: String,
    pub detail: String,
}

impl Subject {
    pub fn body(&self) -> Body {
        let some = |text: String| Some(text).filter(|text| !text.is_empty());
        Body {
            icon: some(self.icon.clone()).map(Icon::named),
            state: self.state,
            text: some(trunc(&self.title, MAX_TITLE)),
            caption: some(clean(&self.label)),
            detail: some(clean(&self.detail)),
            ..Body::default()
        }
    }

    /// The page of actions for the row `id` of the page `parent`. Its own id is `<kind>:<id>`, as
    /// the shell remembers the text and the selection of a page by its id.
    pub fn page(&self, kind: &str, id: &str, parent: &str, placeholder: &str) -> View {
        View {
            id: format!("{kind}:{id}"),
            parent: Some(parent.to_string()),
            placeholder: Some(placeholder.to_string()),
            body: Some(self.body()),
            search: Search::Title,
            sort: Sort::None,
            accent: Accent::Tertiary,
            ..View::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subject_is_the_body_of_its_page() {
        let subject = Subject {
            icon: "working".to_string(),
            state: State::Active,
            title: "Compare\ntwo lamps".to_string(),
            label: "Working".to_string(),
            detail: String::new(),
        };
        let page = subject.page("thread", "44", "history", "Conversation action…");
        assert_eq!(
            serde_json::to_value(page).unwrap(),
            serde_json::json!({
                "id": "thread:44", "parent": "history", "search": "title", "sort": "none",
                "accent": "tertiary", "placeholder": "Conversation action…",
                "body": {
                    "icon": {"name": "working"}, "state": "active",
                    "text": "Compare two lamps", "caption": "Working",
                }
            })
        );
    }
}
