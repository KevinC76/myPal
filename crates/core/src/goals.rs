//! F6 goal mode: goals, drills built from the user's own mistakes, spaced review, progress.
use crate::{chiron::RowExt, llm::extract_json, new_id, now, Pal};
use anyhow::Result;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Goal {
    pub id: String,
    pub text: String,
    pub lang: String,
    pub target_date: String,
    pub created: i64,
    pub patterns: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Drill {
    pub id: String,
    pub goal_id: String,
    pub pattern_id: String,
    /// "fix" (correct your own sentence), "choose" (pick the correct form), "rewrite" (use the rule).
    pub kind: String,
    pub prompt: String,
    pub choices: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct DrillResult {
    pub correct: bool,
    pub expected: String,
    pub feedback: String,
    pub next_review_days: i64,
}

#[derive(Debug, Serialize)]
pub struct PatternProgress {
    pub pattern_id: String,
    pub description: String,
    pub drills_passed: i64,
    pub drills_total: i64,
    pub due_in_days: i64,
    /// Real-world occurrences in the last 14 days vs the 14 before (from mistake memory).
    pub recent: usize,
    pub previous: usize,
    /// True when real-world occurrences dropped, not just when drills pass (F6-AC3).
    pub improved: bool,
}

const DAY: i64 = 86_400;

/// `response` uses `correction` and no longer contains `original` as a word.
pub fn fixed(response: &str, original: &str, correction: &str) -> bool {
    let toks = |s: &str| -> Vec<String> { s.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).map(str::to_lowercase).collect() };
    let has = |hay: &[String], phrase: &str| {
        let p = toks(phrase);
        !p.is_empty() && hay.windows(p.len()).any(|w| w == p.as_slice())
    };
    let words = toks(response);
    // An insertion fix ("I" -> "I really") contains the original words: then only the fix must be there.
    has(&words, correction) && (has(&toks(correction), original) || !has(&words, original))
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let n = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    dot / (n(a) * n(b)).max(f32::EPSILON)
}

pub fn normalize(s: &str) -> String {
    s.to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(|c: char| c.is_whitespace() || ['.', '!', '?', '。'].contains(&c))
        .to_string()
}

impl Pal {
    /// Create a goal and attach the user's patterns most related to it (F6-AC1/2).
    pub async fn add_goal(&self, text: &str, lang: &str, target_date: &str) -> Result<Goal> {
        let id = new_id();
        let patterns = self.goal_patterns_for(text, lang).await?;
        let mut stmts = vec![(
            "INSERT INTO goals (id, text, lang, target_date, created) VALUES ($1,$2,$3,$4,$5)",
            vec![id.clone().into(), text.into(), lang.into(), target_date.into(), now().into()],
        )];
        for p in &patterns {
            stmts.push((
                "INSERT INTO goal_patterns (id, goal_id, pattern_id, due, interval_days) VALUES ($1,$2,$3,$4,1)",
                vec![format!("{id}:{p}").into(), id.clone().into(), p.clone().into(), now().into()],
            ));
        }
        self.db.batch(&stmts).await?;
        Ok(Goal { id, text: text.into(), lang: lang.into(), target_date: target_date.into(), created: now(), patterns })
    }

    /// The LLM picks the user's patterns that the goal covers; embedding similarity is the fallback.
    async fn goal_patterns_for(&self, text: &str, lang: &str) -> Result<Vec<String>> {
        let candidates: Vec<_> = self.patterns(None, Some(lang), None, false).await?.into_iter().take(20).collect();
        if candidates.is_empty() {
            return Ok(vec![]);
        }
        let listing: String = candidates
            .iter()
            .enumerate()
            .map(|(i, p)| format!("{i}. {} ({})\n", p.description, p.label))
            .collect();
        let reply = self
            .llm
            .chat(
                "You match a learner's goal to their recurring mistakes. Reply with JSON only: {\"relevant\":[<numbers of the mistakes the goal is about>]}. Use [] if none fit.",
                &format!("Goal: {text}\nMistakes:\n{listing}"),
                0.0,
            )
            .await?;
        let picked: Vec<String> = extract_json(&reply)
            .and_then(|v| v["relevant"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|n| n.as_u64().and_then(|n| candidates.get(n as usize)))
            .map(|p| p.id.clone())
            .take(5)
            .collect();
        let q = self
            .llm
            .embed(&format!("Instruct: Given a learner's goal, find the writing mistakes it is about\nQuery: {text}"))
            .await?;
        let mut scored = vec![];
        for p in &candidates {
            let ex: Vec<String> = p.examples.iter().map(|(o, c)| format!("{o} -> {c}")).collect();
            let doc = format!("{} ({}; {})", p.description, p.label, ex.join(", "));
            scored.push((cosine(&q, &self.llm.embed(&doc).await?), p.id.clone()));
        }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        let best = scored[0].0;
        let close: Vec<String> = scored.iter().filter(|(s, _)| *s >= best - 0.03).map(|(_, id)| id.clone()).take(3).collect();
        // The model's picks count only where the embedding ranking agrees (top half); picking none or
        // everything carries no signal, so the close embedding matches stand alone then.
        let top_half: Vec<&String> = scored.iter().take(scored.len().div_ceil(2).max(3)).map(|(_, id)| id).collect();
        let agreed: Vec<String> = picked.into_iter().filter(|id| top_half.contains(&id)).collect();
        Ok(if agreed.is_empty() || agreed.len() == candidates.len() { close } else { agreed })
    }

    pub async fn goals(&self) -> Result<Vec<Goal>> {
        let links = self.db.query("SELECT goal_id, pattern_id FROM goal_patterns", vec![]).await?;
        Ok(self
            .db
            .query("SELECT * FROM goals ORDER BY created DESC", vec![])
            .await?
            .iter()
            .map(|g| Goal {
                id: g.s("id"),
                text: g.s("text"),
                lang: g.s("lang"),
                target_date: g.s("target_date"),
                created: g.i("created"),
                patterns: links.iter().filter(|l| l.s("goal_id") == g.s("id")).map(|l| l.s("pattern_id")).collect(),
            })
            .collect())
    }

    async fn goal_exists(&self, goal_id: &str) -> Result<()> {
        if self.db.query("SELECT id FROM goals WHERE id = $1", vec![goal_id.into()]).await?.is_empty() {
            crate::user_bail!("no goal {goal_id}");
        }
        Ok(())
    }

    /// Up to `n` drills for patterns due for review, built from the user's own mistakes.
    pub async fn drills(&self, goal_id: &str, n: usize) -> Result<Vec<Drill>> {
        self.goal_exists(goal_id).await?;
        let due = self
            .db
            .query("SELECT pattern_id FROM goal_patterns WHERE goal_id = $1 AND due <= $2 ORDER BY due", vec![goal_id.into(), now().into()])
            .await?;
        let mut out = vec![];
        for (i, link) in due.iter().take(n).enumerate() {
            let pid = link.s("pattern_id");
            let open = self
                .db
                .query("SELECT * FROM drills WHERE goal_id = $1 AND pattern_id = $2 AND result = -1", vec![goal_id.into(), pid.clone().into()])
                .await?;
            if let Some(d) = open.first() {
                out.push(Drill {
                    id: d.s("id"), goal_id: goal_id.into(), pattern_id: pid, kind: d.s("kind"), prompt: d.s("prompt"),
                    choices: serde_json::from_str(&d.s("choices")).unwrap_or_default(),
                });
                continue;
            }
            let ms = self
                .db
                .query("SELECT sentence, corrected_sentence, original, correction FROM mistakes WHERE pattern_id = $1 AND outcome <> 'dismissed' ORDER BY ts DESC LIMIT 5", vec![pid.clone().into()])
                .await?;
            let Some(m) = ms.get(i % ms.len().max(1)) else { continue };
            let past: i64 = self.db.query("SELECT id FROM drills WHERE pattern_id = $1", vec![pid.clone().into()]).await?.len() as i64;
            let kind = ["fix", "choose", "rewrite"][(past % 3) as usize];
            let (prompt, choices, answer) = match kind {
                "fix" => (format!("Fix this sentence: {}", m.s("sentence")), vec![], m.s("corrected_sentence")),
                "choose" => {
                    let mut c = vec![m.s("correction"), m.s("original")];
                    if past % 2 == 1 {
                        c.reverse();
                    }
                    let blank = m.s("corrected_sentence").replacen(&m.s("correction"), "___", 1);
                    (format!("Choose the correct form: {blank}"), c, m.s("correction"))
                }
                _ => {
                    let d = self.db.query("SELECT description FROM patterns WHERE id = $1", vec![pid.clone().into()]).await?;
                    let rule = d.first().map(|r| r.s("description")).unwrap_or_default();
                    (format!("Write a new sentence that applies this rule correctly: {rule}"), vec![], rule)
                }
            };
            let id = new_id();
            self.db
                .exec(
                    "INSERT INTO drills (id, goal_id, pattern_id, kind, prompt, choices, answer, ts, result, response) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,-1,'')",
                    vec![id.clone().into(), goal_id.into(), pid.clone().into(), kind.into(), prompt.clone().into(),
                         serde_json::to_string(&choices)?.into(), answer.into(), now().into()],
                )
                .await?;
            out.push(Drill { id, goal_id: goal_id.into(), pattern_id: pid, kind: kind.into(), prompt, choices });
        }
        Ok(out)
    }

    /// Grade an answer and reschedule the pattern: pass doubles the interval, fail resets it (F6-AC3).
    pub async fn answer(&self, drill_id: &str, response: &str) -> Result<DrillResult> {
        let rows = self.db.query("SELECT * FROM drills WHERE id = $1", vec![drill_id.into()]).await?;
        let Some(d) = rows.first() else { crate::user_bail!("no drill {drill_id}") };
        if d.i("result") >= 0 {
            crate::user_bail!("drill {drill_id} was already answered");
        }
        let expected = d.s("answer");
        let (correct, feedback) = if d.s("kind") == "rewrite" {
            let reply = self
                .llm
                .chat(
                    "You grade language exercises. Reply with JSON only: {\"correct\":true|false,\"feedback\":\"<one short sentence>\"}",
                    &format!("Rule: {expected}\nStudent sentence: {response}\nIs the sentence grammatical and does it apply the rule correctly?"),
                    0.0,
                )
                .await?;
            let v = extract_json(&reply).unwrap_or_default();
            (v["correct"].as_bool().unwrap_or(false), v["feedback"].as_str().unwrap_or("").to_string())
        } else if d.s("kind") == "fix" {
            // The sentence may hold other mistakes too: pass when this one is fixed.
            let m = self
                .db
                .query(
                    "SELECT original, correction FROM mistakes WHERE corrected_sentence = $1 AND pattern_id = $2 LIMIT 1",
                    vec![expected.clone().into(), d.s("pattern_id").into()],
                )
                .await?;
            let ok = normalize(response) == normalize(&expected)
                || m.first().is_some_and(|m| fixed(response, &m.s("original"), &m.s("correction")));
            (ok, if ok { String::new() } else { format!("Expected: {expected}") })
        } else {
            let ok = normalize(response) == normalize(&expected);
            (ok, if ok { String::new() } else { format!("Expected: {expected}") })
        };
        let link = format!("{}:{}", d.s("goal_id"), d.s("pattern_id"));
        let cur = self.db.query("SELECT interval_days FROM goal_patterns WHERE id = $1", vec![link.clone().into()]).await?;
        let interval = if correct { (cur.first().map(|r| r.i("interval_days")).unwrap_or(1) * 2).min(60) } else { 1 };
        let due = if correct { now() + interval * DAY } else { now() };
        self.db
            .batch(&[
                ("UPDATE drills SET result = $1, response = $2 WHERE id = $3", vec![(correct as i64).into(), response.into(), drill_id.into()]),
                ("UPDATE goal_patterns SET interval_days = $1, due = $2 WHERE id = $3", vec![interval.into(), due.into(), link.into()]),
            ])
            .await?;
        Ok(DrillResult { correct, expected, feedback, next_review_days: if correct { interval } else { 0 } })
    }

    /// Drill results and the real-world trend for each goal pattern (F6-AC4).
    pub async fn progress(&self, goal_id: &str) -> Result<Vec<PatternProgress>> {
        self.goal_exists(goal_id).await?;
        let t = now();
        let mut out = vec![];
        for link in self.db.query("SELECT * FROM goal_patterns WHERE goal_id = $1", vec![goal_id.into()]).await? {
            let pid = link.s("pattern_id");
            let drills = self.db.query("SELECT result FROM drills WHERE pattern_id = $1 AND goal_id = $2 AND result >= 0", vec![pid.clone().into(), goal_id.into()]).await?;
            let ts: Vec<i64> = self
                .db
                .query("SELECT ts FROM mistakes WHERE pattern_id = $1 AND outcome <> 'dismissed' AND ts >= $2", vec![pid.clone().into(), (t - 28 * DAY).into()])
                .await?
                .iter()
                .map(|r| r.i("ts"))
                .collect();
            let recent = ts.iter().filter(|&&x| x >= t - 14 * DAY).count();
            let previous = ts.len() - recent;
            let d = self.db.query("SELECT description FROM patterns WHERE id = $1", vec![pid.clone().into()]).await?;
            out.push(PatternProgress {
                description: d.first().map(|r| r.s("description")).unwrap_or_default(),
                drills_passed: drills.iter().filter(|r| r.i("result") == 1).count() as i64,
                drills_total: drills.len() as i64,
                due_in_days: ((link.i("due") - t).max(0) + DAY - 1) / DAY,
                recent,
                previous,
                improved: previous > 0 && recent < previous,
                pattern_id: pid,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn normalizes_answers() {
        assert_eq!(super::normalize("  She  WENT home. "), super::normalize("she went home"));
        assert!(super::fixed("Yesterday she went to the shop", "go", "went"));
        assert!(!super::fixed("Yesterday she go to the shop", "go", "went"));
        assert!(super::fixed("He has two cats.", "cat", "cats"));
    }
}
