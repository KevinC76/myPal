//! F2 mistake memory: store each mistake, embed it, link it to a pattern; offline queue.
use crate::{chiron::RowExt, config::home, llm::extract_json, new_id, now, Pal, Span};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs::{File, OpenOptions};
use std::path::Path;

pub const PATTERNS: &str = "mypal_patterns";
pub const SENTENCES: &str = "mypal_sentences";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mistake {
    pub id: String,
    pub ts: i64,
    pub lang: String,
    pub category: String,
    pub original: String,
    pub correction: String,
    pub sentence: String,
    pub corrected_sentence: String,
    pub explanation: String,
    pub app: String,
    /// "accepted" | "shown" | "dismissed"
    pub outcome: String,
    pub pattern_id: String,
}

/// A record call waiting for the server (F2-AC3).
#[derive(Serialize, Deserialize)]
struct Queued {
    span: Span,
    app: String,
    outcome: String,
    ts: i64,
}

pub(crate) fn queue_path() -> std::path::PathBuf {
    home().join("queue.jsonl")
}

pub const OUTCOMES: [&str; 3] = ["accepted", "shown", "dismissed"];

fn check_outcome(outcome: &str) -> Result<()> {
    if !OUTCOMES.contains(&outcome) {
        crate::user_bail!("unknown outcome {outcome:?}: use one of {}", OUTCOMES.join(", "));
    }
    Ok(())
}

fn lock_file(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().create(true).truncate(false).write(true).open(path)
}

/// Run `f` on the queue's lines while no other process edits the file. Never hold this across an await.
fn edit_queue<T>(path: &Path, f: impl FnOnce(&mut Vec<String>) -> T) -> std::io::Result<T> {
    let lock = lock_file(&path.with_extension("lock"))?;
    lock.lock()?; // released when `lock` drops, also if the process dies
    let body = match std::fs::read_to_string(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        r => r.unwrap_or_default(),
    };
    let mut lines: Vec<String> = body.lines().filter(|l| !l.trim().is_empty()).map(str::to_string).collect();
    let before = lines.clone();
    let out = f(&mut lines);
    if lines != before {
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, lines.iter().map(|l| format!("{l}\n")).collect::<String>())?;
        std::fs::rename(&tmp, path)?;
    }
    Ok(out)
}

/// Transport failures are queued; anything else is a real error.
fn is_offline(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.downcast_ref::<reqwest::Error>().is_some_and(|r| r.is_connect() || r.is_timeout()))
}

/// Qwen3-style instruction prefix: rule matching needs it to beat word overlap.
pub fn rule_query(text: &str) -> String {
    format!("Instruct: Match a writing mistake to the grammar rule it breaks\nQuery: {text}")
}

/// What a pattern's vector encodes: its rule plus the words of its first mistake, so one badly
/// worded description cannot pull unrelated mistakes in.
pub fn rule_doc(description: &str, label: &str) -> String {
    format!("{description} Example: {label}")
}

pub fn pattern_key(category: &str, original: &str, correction: &str) -> String {
    format!("{category}: {original} -> {correction}")
}

impl Pal {
    /// Store a mistake with its outcome. Dismissed spans are kept only as feedback (no pattern).
    pub async fn record(&self, span: &Span, app: &str, outcome: &str) -> Result<Mistake> {
        check_outcome(outcome)?;
        self.record_at(span, app, outcome, now(), None).await
    }

    /// `corrected` overrides the corrected sentence when the caller fixed every span in it.
    pub async fn record_corrected(&self, span: &Span, app: &str, outcome: &str, corrected: &str) -> Result<Mistake> {
        check_outcome(outcome)?;
        self.record_at(span, app, outcome, now(), Some(corrected)).await
    }

    async fn record_at(&self, span: &Span, app: &str, outcome: &str, ts: i64, corrected: Option<&str>) -> Result<Mistake> {
        // By default only this mistake's fix: other spans may be dismissed as false alarms.
        let corrected_sentence =
            corrected.map(str::to_string).unwrap_or_else(|| crate::check::fix_one(&span.sentence, span));
        let mut m = Mistake {
            id: new_id(),
            ts,
            lang: span.language.clone(),
            category: span.category.clone(),
            original: span.original.clone(),
            correction: span.correction.clone(),
            sentence: span.sentence.clone(),
            corrected_sentence,
            explanation: span.explanation.clone(),
            app: app.into(),
            outcome: outcome.into(),
            pattern_id: String::new(),
        };
        if outcome != "dismissed" {
            m.pattern_id = self.link_pattern(&m).await?;
            // It came back: no longer mastered. (No table before `mypal init`: nothing to clear.)
            let _ = self.db.exec("DELETE FROM mastered WHERE id = $1", vec![m.pattern_id.clone().into()]).await;
            self.upsert_sentence(&m).await?;
        }
        self.insert_mistake(&m).await?;
        Ok(m)
    }

    pub(crate) async fn insert_mistake(&self, m: &Mistake) -> Result<()> {
        self.db
            .exec(
                "INSERT INTO mistakes (id, ts, lang, category, original, correction, sentence, corrected_sentence, explanation, app, outcome, pattern_id) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
                vec![m.id.clone().into(), m.ts.into(), m.lang.clone().into(), m.category.clone().into(),
                     m.original.clone().into(), m.correction.clone().into(), m.sentence.clone().into(),
                     m.corrected_sentence.clone().into(), m.explanation.clone().into(), m.app.clone().into(),
                     m.outcome.clone().into(), m.pattern_id.clone().into()],
            )
            .await
    }

    /// Link a mistake to its pattern (F2-AC2): the same wrong/right pair joins its pattern; otherwise
    /// the mistake joins the pattern whose *rule* it matches (embedding of "wrong -> right: why" against
    /// each pattern's rule description), when that match is clear; else it starts a new pattern.
    async fn link_pattern(&self, m: &Mistake) -> Result<String> {
        let same = self
            .db
            .query(
                "SELECT pattern_id FROM mistakes WHERE original = $1 AND correction = $2 AND lang = $3 AND pattern_id <> '' LIMIT 1",
                vec![m.original.clone().into(), m.correction.clone().into(), m.lang.clone().into()],
            )
            .await?;
        if let Some(r) = same.first() {
            return Ok(r.s("pattern_id"));
        }
        let q = self.llm.embed(&rule_query(&format!("{} -> {}: {}", m.original, m.correction, m.explanation))).await?;
        // Embeddings alone confuse near rules and the small model says "yes" too easily, so: a very
        // close rule joins directly; a plausible one (>= threshold) must also be confirmed by the model.
        let hits = self.db.search(PATTERNS, &q, 3, json!({"lang": m.lang})).await?;
        for h in hits.iter().filter(|h| h.score >= self.cfg.pattern_threshold) {
            if h.score >= 0.82 || self.same_rule(m, &h.id).await.unwrap_or(false) {
                return Ok(h.id.clone());
            }
        }
        let id = new_id();
        let key = pattern_key(&m.category, &m.original, &m.correction);
        let description = self.describe_pattern(m).await.unwrap_or_else(|_| key.clone());
        self.db
            .exec(
                "INSERT INTO patterns (id, lang, category, label, description, created, suppressed) VALUES ($1,$2,$3,$4,$5,$6,0)",
                vec![id.clone().into(), m.lang.clone().into(), m.category.clone().into(), key.clone().into(),
                     description.clone().into(), now().into()],
            )
            .await?;
        self.upsert_pattern_vector(&id, &m.lang, &m.category, &rule_doc(&description, &key)).await?;
        Ok(id)
    }

    async fn same_rule(&self, m: &Mistake, pattern_id: &str) -> Result<bool> {
        let r = self.db.query("SELECT description FROM patterns WHERE id = $1", vec![pattern_id.into()]).await?;
        let Some(rule) = r.first().map(|r| r.s("description")) else { return Ok(false) };
        let reply = self
            .llm
            .chat(
                "You decide whether a writing mistake is an instance of a grammar or spelling rule. Answer with JSON only: {\"same_rule\": true} or {\"same_rule\": false}.",
                &format!("Mistake: \"{}\" should be \"{}\" in: {}\nRule: {rule}\nIs this mistake an instance of this rule?", m.original, m.correction, m.sentence),
                0.0,
            )
            .await?;
        Ok(extract_json(&reply).and_then(|v| v["same_rule"].as_bool()).unwrap_or(false))
    }

    /// The corrected sentence's vector (similar-sentence search, correct-usage examples).
    pub(crate) async fn upsert_sentence(&self, m: &Mistake) -> Result<()> {
        let v = self.llm.embed(&m.corrected_sentence).await?;
        let payload = json!({"text": m.corrected_sentence, "lang": m.lang, "category": m.category,
                             "pattern_id": m.pattern_id, "mistake_id": m.id});
        self.db.upsert(SENTENCES, &m.id, &v, payload).await
    }

    pub(crate) async fn upsert_pattern_vector(&self, id: &str, lang: &str, category: &str, description: &str) -> Result<()> {
        let v = self.llm.embed(&rule_query(description)).await?;
        self.db.upsert(PATTERNS, id, &v, json!({"lang": lang, "category": category, "pattern_id": id})).await
    }

    async fn describe_pattern(&self, m: &Mistake) -> Result<String> {
        let reply = self
            .llm
            .chat(
                "You name the general grammar or spelling rule a writing mistake breaks, in one plain sentence, in English. Examples: go -> goes (\"He go home\") is \"Verbs take -s with he, she or it in the present tense.\"; recieved -> received is \"Spelling: i before e except after c.\"; cat -> cats (\"two cat\") is \"Nouns are plural after a number above one.\"; kepasar -> ke pasar is \"The preposition ke is written apart from the noun.\" Reply with JSON only: {\"description\":\"...\"}",
                &format!("Language: {}\nCategory: {}\nWrong: {}\nRight: {}\nWhy: {}", m.lang, m.category, m.original, m.correction, m.explanation),
                0.2,
            )
            .await?;
        extract_json(&reply)
            .and_then(|v| v["description"].as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("no description"))
    }

    /// Record, or queue locally when the server is unreachable. `None` = queued.
    pub async fn record_or_queue(&self, span: &Span, app: &str, outcome: &str) -> Result<Option<Mistake>> {
        check_outcome(outcome)?;
        let _ = self.flush_queue().await;
        match self.record(span, app, outcome).await {
            Ok(m) => Ok(Some(m)),
            Err(e) if is_offline(&e) => {
                std::fs::create_dir_all(home())?;
                let line = serde_json::to_string(&Queued { span: span.clone(), app: app.into(), outcome: outcome.into(), ts: now() })?;
                edit_queue(&queue_path(), |q| q.push(line))?;
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// Deliver queued records in order; stops at the first failure. Returns how many were sent.
    pub async fn flush_queue(&self) -> Result<usize> {
        if self.queued() == 0 {
            return Ok(0);
        }
        // The CLI and every agent share the queue: one sender at a time, or a row is stored twice.
        let sender = lock_file(&home().join("queue.flush.lock"))?;
        if sender.try_lock().is_err() {
            return Ok(0);
        }
        let mut sent = 0;
        while let Some(line) = edit_queue(&queue_path(), |q| q.first().cloned())? {
            let q: Queued = serde_json::from_str(&line)?;
            if self.record_at(&q.span, &q.app, &q.outcome, q.ts, None).await.is_err() {
                break;
            }
            // Only the sender removes rows, and new ones go to the end: the first is still this one
            // (unless `delete all` emptied the queue meanwhile).
            edit_queue(&queue_path(), |q| {
                if q.first() == Some(&line) {
                    q.remove(0);
                }
            })?;
            sent += 1;
        }
        Ok(sent)
    }

    pub fn queued(&self) -> usize {
        std::fs::read_to_string(queue_path()).map(|b| b.lines().filter(|l| !l.trim().is_empty()).count()).unwrap_or(0)
    }

    pub async fn mistakes(&self, limit: i64) -> Result<Vec<Mistake>> {
        let rows = self
            .db
            .query(&format!("SELECT * FROM mistakes ORDER BY ts DESC LIMIT {}", limit.max(0)), vec![])
            .await?;
        Ok(rows.iter().map(row_to_mistake).collect())
    }
}

pub(crate) fn row_to_mistake(r: &crate::chiron::Row) -> Mistake {
    Mistake {
        id: r.s("id"),
        ts: r.i("ts"),
        lang: r.s("lang"),
        category: r.s("category"),
        original: r.s("original"),
        correction: r.s("correction"),
        sentence: r.s("sentence"),
        corrected_sentence: r.s("corrected_sentence"),
        explanation: r.s("explanation"),
        app: r.s("app"),
        outcome: r.s("outcome"),
        pattern_id: r.s("pattern_id"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_edits_from_many_writers_lose_nothing() {
        let dir = std::env::temp_dir().join(format!("mypal-queue-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("queue.jsonl");
        std::thread::scope(|s| {
            for w in 0..8 {
                let path = &path;
                s.spawn(move || (0..25).for_each(|i| edit_queue(path, |q| q.push(format!("{w}-{i}"))).unwrap()));
            }
        });
        let mut seen = std::collections::HashSet::new();
        while let Some(l) = edit_queue(&path, |q| (!q.is_empty()).then(|| q.remove(0))).unwrap() {
            assert!(seen.insert(l));
        }
        assert_eq!(seen.len(), 200);
        // A second sender is refused while the first holds the lock, even in the same process.
        let (a, b) = (lock_file(&dir.join("f")).unwrap(), lock_file(&dir.join("f")).unwrap());
        a.try_lock().unwrap();
        assert!(b.try_lock().is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn outcomes_are_checked() {
        assert!(OUTCOMES.iter().all(|o| check_outcome(o).is_ok()));
        assert!(check_outcome("bogus").unwrap_err().is::<crate::UserError>());
    }
}
