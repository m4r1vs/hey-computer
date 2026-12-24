//! Hidden `debug …` commands, each checking one part on its own.

use std::sync::Arc;

use anyhow::Result;

use crate::conductor::{self, Outcome};
use crate::config::Config;
use crate::context;
use crate::environment;
use crate::ipc;
use crate::notify::compose::{Target, compose};
use crate::notify::macos;
use crate::present::{self, Desktop, Limits, Presentation, Presenter};
use crate::protocol::{FailReason, QuestionKind};

/// Check the configuration and print it with every default filled in.
pub fn config(config: &Config) -> Result<()> {
    config.validate()?;
    print!("{}", toml::to_string(config)?);
    Ok(())
}

/// Print the instructions the agent gets.
pub fn instructions(config: &Config, lane: environment::Lane) {
    print!("{}", environment::instructions_for(config, lane));
}

/// Print the ambient context block that would be prepended to a turn.
pub async fn context(config: &Config) {
    if !config.context.is_enabled() {
        eprintln!("ambient context is disabled in config");
        return;
    }
    match context::gather(&config.context).await {
        Some(header) => println!("{header}"),
        None => eprintln!("no ambient context available"),
    }
}

/// Print only the ambient browser context block (exercising the live Hyprland
/// PID / private-window guard regardless of `config.context.browser`).
pub async fn browser_context() {
    match context::gather_browser_only().await {
        Some(header) => println!("{header}"),
        None => eprintln!("no ambient browser context available"),
    }
}

/// Prepare the agent's directory, as the daemon does before starting it.
pub fn prepare(config: &Config) -> Result<()> {
    let paths = environment::prepare(config)?;
    println!("agent directory: {}", paths.agent_dir.display());
    println!("workspace:       {}", paths.workspace.display());
    println!("artifacts:       {}", paths.artifacts.display());
    println!("memory:          {}", paths.memory);
    println!("agent command:   {:?}", paths.agent_command(config));
    println!(
        "settings:        {}",
        serde_json::to_string(&environment::settings_for_display(config)?)?
    );
    Ok(())
}

/// How an answer would be shown.
pub fn classify(config: &Config, text: &str) {
    if present::is_short(text, Limits::from(&config.present)) {
        println!("notification");
        println!("{}", present::to_markup(text));
    } else {
        println!("viewer");
        println!("{}", present::headline(text, 120));
    }
}

/// One request straight to the agent, without a daemon. With `-v` the log
/// shows when each tool call and permission request arrived.
pub async fn prompt(
    config: Config,
    text: String,
    profile: Option<String>,
    attachments: Vec<crate::protocol::Attachment>,
) -> Result<bool> {
    match conductor::ask_once(config, text, profile, attachments).await? {
        Outcome::Answer { text, denied, .. } => {
            println!("{text}");
            for command in denied {
                eprintln!("refused: {command}");
            }
            Ok(true)
        }
        Outcome::Failed { reason, message } => {
            eprintln!("{reason:?}: {message}");
            Ok(false)
        }
    }
}

/// Show one notification of each kind, and keep their buttons working until Ctrl-C.
pub async fn notifications(config: &Config) -> Result<()> {
    // Not those of a real thread, which a click would otherwise answer.
    const FIRST_ID: u64 = 4_000_000_000;
    let project = || Some("example".to_string());
    // Codicons for a terminal and a search, as the tools of a turn have them.
    let icons = || vec!["\u{ea85}".to_string(), "\u{ea6d}".to_string()];
    let answer = |id, schedule: Option<&str>, text: &str| Presentation::ThreadComplete {
        conversation_id: id,
        turn_id: id,
        request: "How are the backups?".to_string(),
        text: text.to_string(),
        denied: Vec::new(),
        profile: None,
        project_slug: project(),
        widgets: Vec::new(),
        icons: icons(),
        elapsed: std::time::Duration::from_secs(60),
        is_voice: false,
        fast_return_secs: 0.0,
        schedule: schedule.map(str::to_string),
    };
    let question = |id, question: &str, kind| Presentation::ThreadQuestion {
        conversation_id: id,
        turn_id: id,
        profile: None,
        project_slug: project(),
        question: question.to_string(),
        kind,
    };
    let status = |status: &str| Presentation::ThreadStatus {
        conversation_id: FIRST_ID,
        turn_id: FIRST_ID,
        profile: None,
        project_slug: project(),
        status: status.to_string(),
        icons: icons(),
    };
    let long = "All **three** backups ran last night and their checksums match. \
                The oldest snapshot went, which freed 40 GB, and the next full backup \
                is due on Sunday. Nothing needs your attention until then.";
    let events = [
        status("Looking at the backups"),
        status("Comparing checksums"),
        answer(FIRST_ID, None, "All **three** backups ran last night."),
        answer(FIRST_ID + 1, None, long),
        answer(FIRST_ID + 2, Some("Morning Brief"), long),
        question(FIRST_ID + 3, "Delete the oldest one?", QuestionKind::YesNo),
        question(FIRST_ID + 4, "Which one should go?", QuestionKind::Open),
        Presentation::ScheduleNotice {
            name: "Backup Check".to_string(),
            body: "The disk is full.".to_string(),
            failed: true,
        },
        Presentation::Failure {
            conversation_id: FIRST_ID + 5,
            turn_id: FIRST_ID + 5,
            reason: FailReason::Timeout,
            message: "It took longer than 120 s.".to_string(),
            profile: None,
            icons: icons(),
        },
        Presentation::DraftReady {
            id: FIRST_ID,
            turn_id: None,
            token: "example".to_string(),
            channel: "signal".to_string(),
            sender: "Carol".to_string(),
            context_note: "Asks whether Friday works".to_string(),
            draft_text: "Friday works, see you then.".to_string(),
            readonly: true,
        },
    ];

    if cfg!(target_os = "macos") && config.present.notifier.is_empty() {
        for event in &events {
            if let Some(notification) = compose(event, Target::Mac) {
                macos::show(&notification.item)
                    .await
                    .map_err(anyhow::Error::msg)?;
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        return Ok(());
    }
    let desktop = Desktop::spawn(&config.present, ipc::runtime_dir()?.join("hey-computer"));
    for event in events {
        desktop.present(event);
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    eprintln!("The buttons work until Ctrl-C.");
    tokio::signal::ctrl_c().await?;
    desktop.finish().await;
    Ok(())
}

/// Show `text` the way the daemon would show an answer to it.
pub async fn present(config: &Config, text: String) -> Result<()> {
    let answers = ipc::runtime_dir()?.join("hey-computer");
    let desktop = Desktop::spawn(&config.present, answers);
    let presenter: Arc<Desktop> = Arc::clone(&desktop);
    presenter.present(Presentation::ThreadComplete {
        conversation_id: 1,
        turn_id: 1,
        request: "debug present".to_string(),
        text,
        denied: Vec::new(),
        profile: None,
        project_slug: None,
        widgets: Vec::new(),
        icons: Vec::new(),
        elapsed: std::time::Duration::from_secs(1),
        is_voice: false,
        fast_return_secs: config.threads.fast_return_secs,
        schedule: None,
    });
    desktop.finish().await;
    Ok(())
}
