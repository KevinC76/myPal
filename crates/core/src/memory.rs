//! F2 mistake memory: store each mistake, embed it, link it to a pattern; offline queue.
use crate::{chiron::RowExt, config::home, llm::extract_json, new_id, now, Pal, Span};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::Write;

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

fn queue_path() -> std::path::PathBuf {
    home().join("queue.jsonl")
}

/// Transport failures are queued; anything else is a real error.
fn is_offline(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.downcast_ref::<reqwest::Error>().is_some_and(|r| r.is_connect() || r.is_timeout()))
}

pub fn pattern_key(category: &str, original: &str, correction: &str) -> String {
    format!("{category}: {original} -> {correction}")
}

impl Pal {
    /// Store a mistake with its outcome. Dismissed spans are kept only as feedback (no pattern).
    pub async fn record(&self, span: &Span, app: &str, outcome: &str) -> Result<Mistake> {
        self.record_at(span, app, outcome, now(), None).await
    }

    /// `corrected` overrides the corrected sentence when the caller fixed every span in it.
    pub async fn record_corrected(&self, span: &Span, app: &str, outcome: &str, corrected: &str) -> Result<Mistake> {
        self.record_at(span, app, outcome, now(), Some(corrected)).await
    }

    async fn record_at(&self, span: &Span, app: &str, outcome: &str, ts: i64, corrected: Option<&str>) -> Result<Mistake> {
        // By default only this mistake's fix: other spans may be dismissed as false alarms.
        let corrected_sentence =
            corrected.map(str::to_string).unwrap_or_else(|| span.sentence.replacen(&span.original, &span.correction, 1));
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
            let v = self.llm.embed(&m.corrected_sentence).await?;
            let payload = json!({"text": m.corrected_sentence, "lang": m.lang, "category": m.category,
                                 "pattern_id": m.pattern_id, "mistake_id": m.id});
            self.db.upsert(SENTENCES, &m.id, &v, payload).await?;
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

    /// Nearest pattern of the same language and category above the threshold, else a new one (F2-AC2).
    async fn link_pattern(&self, m: &Mistake) -> Result<String> {
        let key = pattern_key(&m.category, &m.original, &m.correction);
        let v = self.llm.embed(&key).await?;
        let hits = self.db.search(PATTERNS, &v, 5, json!({"lang": m.lang, "category": m.category})).await?;
        if let Some(h) = hits.first().filter(|h| h.score >= self.cfg.pattern_threshold) {
            return Ok(h.id.clone());
        }
        // Not the same words: ask whether it breaks the same rule as a nearby pattern (car->cars, cat->cats).
        if let Some(id) = self.same_rule(m, &hits).await.unwrap_or(None) {
            return Ok(id);
        }
        let id = new_id();
        let description = self.describe_pattern(m).await.unwrap_or_else(|_| key.clone());
        self.db
            .exec(
                "INSERT INTO patterns (id, lang, category, label, description, created, suppressed) VALUES ($1,$2,$3,$4,$5,$6,0)",
                vec![id.clone().into(), m.lang.clone().into(), m.category.clone().into(), key.into(),
                     description.into(), now().into()],
            )
            .await?;
        self.db.upsert(PATTERNS, &id, &v, json!({"lang": m.lang, "category": m.category, "pattern_id": id})).await?;
        Ok(id)
    }

    async fn same_rule(&self, m: &Mistake, hits: &[crate::chiron::Hit]) -> Result<Option<String>> {
        let ids: Vec<String> = hits.iter().filter(|h| h.score >= 0.5).map(|h| h.id.clone()).collect();
        if ids.is_empty() {
            return Ok(None);
        }
        let mut rules = vec![];
        for id in &ids {
            let r = self.db.query("SELECT description FROM patterns WHERE id = $1", vec![id.clone().into()]).await?;
            rules.push(r.first().map(|r| r.s("description")).unwrap_or_default());
        }
        let listing: String = rules.iter().enumerate().map(|(i, d)| format!("{}. {d}\n", i + 1)).collect();
        let reply = self
            .llm
            .chat(
                "You group writing mistakes by the rule they break. Reply with JSON only: {\"rule\": <number of the rule this mistake breaks, or 0 if none fits>}",
                &format!("Mistake: \"{}\" should be \"{}\" in: {}\nWhy: {}\nRules:\n{listing}", m.original, m.correction, m.sentence, m.explanation),
                0.0,
            )
            .await?;
        let n = extract_json(&reply).and_then(|v| v["rule"].as_u64()).unwrap_or(0) as usize;
        Ok((1..=ids.len()).contains(&n).then(|| ids[n - 1].clone()))
    }

    async fn describe_pattern(&self, m: &Mistake) -> Result<String> {
        let reply = self
            .llm
            .chat(
                "You name recurring writing mistakes. Reply with JSON only: {\"description\":\"<one plain sentence naming the general rule, not this exact sentence>\"}",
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
        let _ = self.flush_queue().await;
        match self.record(span, app, outcome).await {
            Ok(m) => Ok(Some(m)),
            Err(e) if is_offline(&e) => {
                std::fs::create_dir_all(home())?;
                let line = serde_json::to_string(&Queued { span: span.clone(), app: app.into(), outcome: outcome.into(), ts: now() })?;
                let mut f = std::fs::OpenOptions::new().create(true).append(true).open(queue_path())?;
                writeln!(f, "{line}")?;
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// Deliver queued records in order; stops at the first failure. Returns how many were sent.
    pub async fn flush_queue(&self) -> Result<usize> {
        let Ok(body) = std::fs::read_to_string(queue_path()) else { return Ok(0) };
        let lines: Vec<&str> = body.lines().filter(|l| !l.trim().is_empty()).collect();
        let mut sent = 0;
        for l in &lines {
            let q: Queued = serde_json::from_str(l)?;
            if self.record_at(&q.span, &q.app, &q.outcome, q.ts, None).await.is_err() {
                break;
            }
            sent += 1;
        }
        let rest = lines[sent..].join("\n");
        std::fs::write(queue_path(), if rest.is_empty() { rest } else { rest + "\n" })?;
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
