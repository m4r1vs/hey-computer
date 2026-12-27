//! `dev_triage`: issues and merge requests that want attention.

use super::super::data::{self, Obj, https, join, line, some};
use super::super::limits::{LABEL_CHARS, TITLE_CHARS};
use super::super::tree::{Icon, Node, Tone};
use super::{
    Build, Item, badge, button, cut_code, cut_note, fenced, lines, main_button, more, prompt,
    quoted, raw, section, shown,
};

const ROWS: usize = 25;
const STAGES: usize = 12;
/// Of a failed job's log. It goes into a prompt as a whole, and the prompt
/// has to stay one that can be read before it is sent.
const LOG_LINES: usize = 40;
const LOG_CHARS: usize = 1_400;

pub(super) fn fill(build: &mut Build, data: Obj<'_>) {
    let issues = data.list("issues");
    let merge_requests = data.list("mergeRequests");
    let rows = |list: &[serde_json::Value]| list.iter().filter(|row| row.is_object()).count();
    if rows(issues) + rows(merge_requests) == 0 {
        return;
    }
    build.subtitle = Some(format!(
        "{} issues · {} MRs",
        rows(issues),
        rows(merge_requests)
    ));

    let (issues, hidden) = shown(issues, ROWS);
    let mut rows = Vec::new();
    for (i, issue) in issues {
        let issue = Obj::of(issue);
        let ident = some(line(&issue.text("identifier"), 40))
            .unwrap_or_else(|| line(&issue.text("id"), 40));
        let title = line(&issue.text("title"), TITLE_CHARS);
        let mut item = Item::titled(match (title.as_str(), ident.as_str()) {
            ("", "") => "Untitled issue",
            ("", ident) => ident,
            (title, _) => title,
        });
        item.meta = some(ident.clone()).filter(|_| !title.is_empty());
        item.url = https(&issue.text("url"));
        item.tone = match issue.text("priority").to_lowercase().as_str() {
            "urgent" => Tone::Bad,
            "high" => Tone::Warn,
            _ => Tone::Neutral,
        };
        let project = line(&issue.text("project"), LABEL_CHARS);
        let assignee = some(line(&issue.text("assignee"), LABEL_CHARS))
            .map(|who| {
                if who.contains('@') {
                    who
                } else {
                    format!("@{who}")
                }
            })
            .unwrap_or_default();
        item.subtitle = join(&[&project, &assignee], " · ");

        let mut row = Vec::new();
        let status = line(&issue.text("status"), 40);
        if !status.is_empty() {
            row.push(badge(status, Tone::Neutral));
        }
        // Without an identifier there is nothing to ask about. It stands in
        // the prompt as it is, so it has to look like one.
        if let Some(ident) = data::id(&ident) {
            let titled = if title.is_empty() {
                String::new()
            } else {
                format!(" ({})", quoted(&title))
            };
            row.push(button(
                format!("issue.{i}.summarize"),
                "Summarize",
                prompt(format!(
                    "Summarize Linear issue {ident}{titled} including recent comments and acceptance criteria."
                )),
            ));
            row.push(button(
                format!("issue.{i}.review"),
                "Move to Review",
                prompt(format!(
                    "Move Linear issue {ident} to In Review and summarize readiness."
                )),
            ));
        }
        if !row.is_empty() {
            item.children.push(Node::Row { children: row });
        }
        rows.push(item.node());
    }
    rows.extend(more(hidden));
    if !rows.is_empty() {
        build.push(section(
            "Linear Issues",
            vec![Node::List { children: rows }],
        ));
    }

    let (merge_requests, hidden) = shown(merge_requests, ROWS);
    let mut rows = Vec::new();
    for (i, mr) in merge_requests {
        let mr = Obj::of(mr);
        let iid = some(line(&mr.text("iid"), 24)).unwrap_or_else(|| line(&mr.text("id"), 24));
        let iid = match iid.as_str() {
            "" => "!—".to_string(),
            iid if iid.starts_with('!') => iid.to_string(),
            iid => format!("!{iid}"),
        };
        let title = line(&mr.text("title"), TITLE_CHARS);
        let mut item = Item::titled(if title.is_empty() { &iid } else { &title });
        item.meta = (!title.is_empty()).then(|| iid.clone());
        item.url = https(&mr.text("url"));

        let repo = line(&mr.text("repo"), LABEL_CHARS);
        let source = line(&mr.text("sourceBranch"), LABEL_CHARS);
        let target = line(&mr.text("targetBranch"), LABEL_CHARS);
        let branches = match (source.as_str(), target.as_str()) {
            ("", "") => String::new(),
            (source, "") => source.to_string(),
            ("", target) => format!("→ {target}"),
            (source, target) => format!("{source} → {target}"),
        };
        let approvals = match line(&mr.text("approvals"), 24).as_str() {
            "" => String::new(),
            "1" => "1 approval".to_string(),
            n => format!("{n} approvals"),
        };
        item.subtitle = join(&[&repo, &branches, &approvals], " · ");

        let pipeline = mr.obj("pipeline");
        let stages: Vec<Node> = pipeline
            .list("stages")
            .iter()
            .take(STAGES)
            .map(|stage| {
                let stage = Obj::of(stage);
                let name = some(line(&stage.text("name"), 40)).unwrap_or_else(|| "stage".into());
                let (tone, icon) = match stage.text("status").to_lowercase().as_str() {
                    "passed" | "success" | "ok" => (Tone::Good, Some(Icon::Check)),
                    "failed" | "error" => (Tone::Bad, Some(Icon::Error)),
                    "running" | "pending" => (Tone::Accent, Some(Icon::Clock)),
                    _ => (Tone::Neutral, None),
                };
                Node::Badge {
                    text: name,
                    tone,
                    icon,
                }
            })
            .collect();
        if !stages.is_empty() {
            item.children.push(Node::Row { children: stages });
        }

        let failed = pipeline.obj("failedJob");
        if failed.is_some() {
            let job = line(&failed.text("name"), LABEL_CHARS);
            let (mut log, whole) = cut_code(&raw(failed, "snippet"), LOG_LINES, LOG_CHARS);
            // The log goes into the prompt as the card shows it, or not at all.
            if !build.takes(&[&log]) {
                log.clear();
            }
            let mut inside = Vec::new();
            if !log.trim().is_empty() {
                inside.push(Node::Code {
                    lang: None,
                    text: String::new(),
                    lines: lines(&log, ""),
                });
                inside.extend(cut_note(whole));
            }
            let named = quoted(if job.is_empty() { "test" } else { job.as_str() });
            // The number as it is only if it looks like one.
            let on_mr = match data::id(&iid) {
                Some(iid) => format!(" on MR {iid}"),
                None => String::new(),
            };
            let on = if branches.is_empty() {
                String::new()
            } else {
                format!(" (branch {})", quoted(&branches))
            };
            inside.push(main_button(
                format!("mr.{i}.diagnose"),
                "Diagnose CI Failure",
                None,
                prompt(match fenced(&log).filter(|_| !log.trim().is_empty()) {
                    None => format!(
                        "Diagnose the failing GitLab CI job {named}{on_mr}{on} and propose a fix."
                    ),
                    Some(log) => format!(
                        "Diagnose the failing GitLab CI job {named}{on_mr}{on} and propose a fix:\n\n{log}"
                    ),
                }),
            ));
            item.children.push(Node::Disclosure {
                title: if job.is_empty() {
                    "Failed job".to_string()
                } else {
                    job
                },
                open: true,
                children: inside,
            });
        }
        rows.push(item.node());
    }
    rows.extend(more(hidden));
    if !rows.is_empty() {
        build.push(section(
            "GitLab Merge Requests",
            vec![Node::List { children: rows }],
        ));
    }
}
