//! `mypal` — every myPal feature from the terminal. All output is JSON.
use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use mypal_core::{config::Config, Pal};
use serde_json::{json, Value};
use std::io::Read;

#[derive(Parser)]
#[command(name = "mypal", about = "Writing assistant that learns your mistakes (Meridian + ChironDB)")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// First run: Meridian account/key (Keychain), schema, demo-mode probe. Idempotent.
    Init,
    /// Stack health, mode, counts, offline queue.
    Status,
    /// F1: check text ("-" = stdin). --record stores every span with that outcome (F2).
    Check { text: String, #[arg(long, value_parser = mypal_core::OUTCOMES)] record: Option<String>, #[arg(long, default_value = "cli")] app: String },
    /// F2: recent mistakes.
    Mistakes { #[arg(long, default_value_t = 20)] limit: i64 },
    /// F3: patterns ranked by frequency.
    Patterns { #[arg(long)] days: Option<i64>, #[arg(long)] lang: Option<String>, #[arg(long)] category: Option<String>, #[arg(long)] all: bool },
    /// F3: correct-usage examples for a pattern.
    Examples { pattern: String },
    /// F3: mark a pattern as not a mistake (--undo to flag it again).
    Suppress { pattern: String, #[arg(long)] undo: bool },
    /// F3: check a pattern off as mastered (--undo puts it back on the list).
    Master { pattern: String, #[arg(long)] undo: bool },
    /// F1: a clearer, more effective version of one sentence (null when it is fine).
    Suggest { text: String },
    /// F1: stronger words for correct but weak ones ("-" = stdin); runs the check first.
    Words { text: String },
    /// F4: rewrites of a sentence or alternatives for a word.
    Improve { text: String, #[arg(long, default_value = "neutral")] tone: String },
    /// F5: translate (source language detected).
    Translate { text: String, #[arg(long)] to: String, #[arg(long, default_value = "default")] formality: String },
    /// F5: alternatives for a phrase in a translation.
    Alternatives { phrase: String, #[arg(long = "in")] translation: String, #[arg(long)] to: String },
    /// F6: goal mode.
    Goal { #[command(subcommand)] cmd: GoalCmd },
    /// F7: delete data.
    Delete { #[command(subcommand)] what: DeleteCmd },
    /// F7: export everything as JSON (stdout).
    Export,
    /// F7: import an export file.
    Import { file: String },
    /// F2: deliver mistakes queued while the server was down.
    Flush,
    /// F7: settings.
    Config { #[command(subcommand)] cmd: ConfigCmd },
}

#[derive(Subcommand)]
enum GoalCmd {
    Add { text: String, #[arg(long)] lang: String, #[arg(long, default_value = "")] target_date: String },
    List,
    Drill { goal: String, #[arg(short, default_value_t = 3)] n: usize },
    Answer { drill: String, response: String },
    Progress { goal: String },
}

#[derive(Subcommand)]
enum DeleteCmd {
    Mistake { id: String },
    Pattern { id: String },
    /// A goal and its drills; your mistakes and patterns stay
    Goal { id: String },
    /// Unix seconds, from inclusive, to exclusive.
    Range { from: i64, to: i64 },
    All { #[arg(long)] yes: bool },
}

#[derive(Subcommand)]
enum ConfigCmd {
    Show,
    Set { key: String, value: String },
}

/// A mistake delivered later from the offline queue shows as `{"queued": true}`, not null.
fn recorded_or_queued(m: Option<mypal_core::Mistake>) -> Value {
    m.map_or(json!({"queued": true}), |m| serde_json::to_value(m).unwrap_or_default())
}

fn arg_text(t: String) -> Result<String> {
    if t != "-" {
        return Ok(t);
    }
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s)?;
    Ok(s)
}

#[tokio::main]
async fn main() {
    match run(Cli::parse().cmd).await {
        Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
        Err(e) => {
            eprintln!("{}", json!({"error": format!("{e:#}")}));
            std::process::exit(1);
        }
    }
}

async fn run(cmd: Cmd) -> Result<Value> {
    if let Cmd::Config { cmd } = cmd {
        let mut c = Config::load()?;
        if let ConfigCmd::Set { key, value } = cmd {
            c.set(&key, &value)?;
            c.save()?;
        }
        return Ok(serde_json::to_value(c)?);
    }
    let mut pal = Pal::load()?;
    let v = match cmd {
        Cmd::Init => pal.init().await?,
        Cmd::Status => pal.status().await,
        Cmd::Check { text, record, app } => {
            let text = arg_text(text)?;
            let spans = pal.check(&text).await?;
            let mut recorded = vec![];
            if let Some(outcome) = record {
                for s in &spans {
                    // Every span of this check gets the same outcome, so the corrected sentence has them all fixed.
                    let corrected = mypal_core::fix_all(&s.sentence, &spans);
                    recorded.push(match pal.record_corrected(s, &app, &outcome, &corrected).await {
                        Ok(m) => serde_json::to_value(m)?,
                        Err(_) => recorded_or_queued(pal.record_or_queue(s, &app, &outcome).await?),
                    });
                }
            }
            json!({"spans": spans, "recorded": recorded})
        }
        Cmd::Mistakes { limit } => serde_json::to_value(pal.mistakes(limit).await?)?,
        Cmd::Patterns { days, lang, category, all } => serde_json::to_value(pal.patterns(days, lang.as_deref(), category.as_deref(), all).await?)?,
        Cmd::Examples { pattern } => serde_json::to_value(pal.examples(&pattern).await?)?,
        Cmd::Suppress { pattern, undo } => {
            pal.suppress(&pattern, !undo).await?;
            json!({"pattern": pattern, "suppressed": !undo})
        }
        Cmd::Suggest { text } => json!({"suggestion": pal.better_sentence(&arg_text(text)?).await?}),
        Cmd::Words { text } => {
            let text = arg_text(text)?;
            let mistakes = pal.check(&text).await?;
            json!({"words": pal.better_words(&text, &mistakes).await?})
        }
        Cmd::Master { pattern, undo } => {
            pal.master(&pattern, !undo).await?;
            json!({"id": pattern, "mastered": !undo})
        }
        Cmd::Improve { text, tone } => json!({"rewrites": pal.improve(&arg_text(text)?, &tone).await?}),
        Cmd::Translate { text, to, formality } => serde_json::to_value(pal.translate(&arg_text(text)?, &to, &formality).await?)?,
        Cmd::Alternatives { phrase, translation, to } => json!({"alternatives": pal.alternatives(&phrase, &translation, &to).await?}),
        Cmd::Goal { cmd } => match cmd {
            GoalCmd::Add { text, lang, target_date } => serde_json::to_value(pal.add_goal(&text, &lang, &target_date).await?)?,
            GoalCmd::List => serde_json::to_value(pal.goals().await?)?,
            GoalCmd::Drill { goal, n } => serde_json::to_value(pal.drills(&goal, n).await?)?,
            GoalCmd::Answer { drill, response } => serde_json::to_value(pal.answer(&drill, &response).await?)?,
            GoalCmd::Progress { goal } => serde_json::to_value(pal.progress(&goal).await?)?,
        },
        Cmd::Delete { what } => match what {
            DeleteCmd::Mistake { id } => json!({"deleted": pal.delete_mistake(&id).await?}),
            DeleteCmd::Pattern { id } => json!({"deleted": pal.delete_pattern(&id).await?}),
            DeleteCmd::Goal { id } => json!({"deleted": pal.delete_goal(&id).await?}),
            DeleteCmd::Range { from, to } => json!({"deleted": pal.delete_range(from, to).await?}),
            DeleteCmd::All { yes } => {
                anyhow::ensure!(yes, "this deletes every mistake, pattern and goal; pass --yes");
                pal.delete_all().await?;
                json!({"deleted": "all"})
            }
        },
        Cmd::Export => pal.export().await?,
        Cmd::Import { file } => {
            let data: Value = serde_json::from_str(&std::fs::read_to_string(&file).with_context(|| file.clone())?)?;
            json!({"imported": pal.import(&data).await?})
        }
        Cmd::Flush => json!({"sent": pal.flush_queue().await?, "queued": pal.queued()}),
        Cmd::Config { .. } => unreachable!(),
    };
    Ok(v)
}
