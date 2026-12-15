//! F3 common mistakes: ranked patterns, trends, own examples, correct-usage examples.
use crate::{chiron::RowExt, llm::list, memory::SENTENCES, now, Pal};
use anyhow::Result;
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Serialize)]
pub struct PatternStat {
    pub id: String,
    pub lang: String,
    pub category: String,
    pub label: String,
    pub description: String,
    pub count: usize,
    pub last_ts: i64,
    pub suppressed: bool,
    /// When the user checked this pattern off as mastered (unix seconds); cleared when it recurs.
    pub mastered: Option<i64>,
    /// (day as unix-day number, count), oldest first.
    pub trend: Vec<(i64, usize)>,
    /// The user's own (original, correction) pairs, newest first, at most 5.
    pub examples: Vec<(String, String)>,
}

#[derive(Debug, Serialize)]
pub struct Example {
    pub text: String,
    /// "own" (the user's corrected sentence) or "generated" (LLM, F3-AC3 fallback).
    pub source: String,
}

impl Pal {
    /// Patterns ranked by frequency within `days` (None = all time), optionally filtered (F3-AC1/2).
    pub async fn patterns(&self, days: Option<i64>, lang: Option<&str>, category: Option<&str>, include_suppressed: bool) -> Result<Vec<PatternStat>> {
        let since = days.map(|d| now() - d * 86_400).unwrap_or(0);
        // ponytail: aggregates in Rust over one query; move to GROUP BY if history grows large.
        let rows = self
            .db
            .query(
                "SELECT ts, pattern_id, original, correction FROM mistakes WHERE outcome <> 'dismissed' AND ts >= $1 ORDER BY ts DESC",
                vec![since.into()],
            )
            .await?;
        let mut by: HashMap<String, Vec<&crate::chiron::Row>> = HashMap::new();
        for r in &rows {
            by.entry(r.s("pattern_id")).or_default().push(r);
        }
        // Missing before `mypal init` creates the table: then nothing is mastered.
        let mastered: HashMap<String, i64> = self
            .db
            .query("SELECT id, ts FROM mastered", vec![])
            .await
            .unwrap_or_default()
            .iter()
            .map(|r| (r.s("id"), r.i("ts")))
            .collect();
        let mut out = vec![];
        for p in self.db.query("SELECT * FROM patterns", vec![]).await? {
            let suppressed = p.i("suppressed") == 1;
            if (suppressed && !include_suppressed)
                || lang.is_some_and(|l| p.s("lang") != l)
                || category.is_some_and(|c| p.s("category") != c)
            {
                continue;
            }
            let Some(ms) = by.get(&p.s("id")) else { continue };
            let mut trend: BTreeMap<i64, usize> = BTreeMap::new();
            for m in ms {
                *trend.entry(m.i("ts") / 86_400).or_default() += 1;
            }
            out.push(PatternStat {
                id: p.s("id"),
                lang: p.s("lang"),
                category: p.s("category"),
                label: p.s("label"),
                description: p.s("description"),
                count: ms.len(),
                last_ts: ms[0].i("ts"),
                suppressed,
                mastered: mastered.get(&p.s("id")).copied(),
                trend: trend.into_iter().collect(),
                examples: {
                    let mut ex: Vec<(String, String)> = vec![];
                    for m in ms {
                        let pair = (m.s("original"), m.s("correction"));
                        if ex.len() < 5 && !ex.contains(&pair) {
                            ex.push(pair);
                        }
                    }
                    ex
                },
            });
        }
        out.sort_by(|a, b| b.count.cmp(&a.count).then(b.last_ts.cmp(&a.last_ts)));
        Ok(out)
    }

    /// Correct-usage examples: hybrid BM25+vector search over the user's corrected sentences,
    /// topped up with generated ones (marked) when fewer than 2 are found (F3-AC3).
    pub async fn examples(&self, pattern_id: &str) -> Result<Vec<Example>> {
        let rows = self.db.query("SELECT * FROM patterns WHERE id = $1", vec![pattern_id.into()]).await?;
        let Some(p) = rows.first() else { crate::user_bail!("no pattern {pattern_id}") };
        let pairs = self.db.query("SELECT original, correction FROM mistakes WHERE pattern_id = $1", vec![pattern_id.into()]).await?;
        let corrections: Vec<String> = pairs.iter().map(|r| r.s("correction")).collect();
        let originals: Vec<String> = pairs.iter().map(|r| r.s("original")).collect();
        let query = format!("{} {}", corrections.join(" "), p.s("description"));
        let v = self.llm.embed(&query).await?;
        let hits = self.db.text_search(SENTENCES, &query, &v, 5, json!({"lang": p.s("lang")})).await?;
        let mut out: Vec<Example> = hits
            .iter()
            .filter_map(|h| h.payload["text"].as_str())
            // Correct usage = the sentence actually contains one of this pattern's corrections.
            .filter(|t| corrections.iter().any(|c| contains_word(t, c)))
            // ...and no longer contains the mistake itself (only that span was fixed when it was stored).
            .filter(|t| !originals.iter().any(|o| !corrections.iter().any(|c| c.contains(o.as_str())) && contains_word(t, o)))
            .map(|t| Example { text: t.into(), source: "own".into() })
            .collect();
        let mut seen = std::collections::HashSet::new();
        out.retain(|e| seen.insert(e.text.to_lowercase()));
        if out.len() < 2 {
            let reply = self
                .llm
                .chat(
                    "Write 3 complete example sentences (at least five words each) that use a language rule correctly. Reply with JSON only: {\"examples\":[\"...\",\"...\",\"...\"]}",
                    &format!("Language: {}\nRule: {}\nCorrect form: {}", p.s("lang"), p.s("description"), corrections.join(", ")),
                    0.7,
                )
                .await?;
            // JSON when the model follows the format, else one sentence per line.
            for t in list(&reply, "examples").into_iter().filter(|t| t.split_whitespace().count() >= 3).take(3) {
                out.push(Example { text: t, source: "generated".into() });
            }
        }
        Ok(out)
    }

    /// Mark a pattern as "not a mistake" (or undo); suppressed patterns are no longer flagged (F3-AC4).
    /// Check a pattern off as mastered, or put it back on the list (`on = false`).
    async fn pattern_exists(&self, pattern_id: &str) -> Result<()> {
        if !self.db.exists("patterns", pattern_id).await? {
            crate::user_bail!("no pattern {pattern_id}");
        }
        Ok(())
    }

    pub async fn master(&self, pattern_id: &str, on: bool) -> Result<()> {
        self.pattern_exists(pattern_id).await?;
        self.db.exec("DELETE FROM mastered WHERE id = $1", vec![pattern_id.into()]).await?;
        if on {
            self.db.exec("INSERT INTO mastered (id, ts) VALUES ($1, $2)", vec![pattern_id.into(), now().into()]).await?;
        }
        Ok(())
    }

    pub async fn suppress(&self, pattern_id: &str, on: bool) -> Result<()> {
        self.pattern_exists(pattern_id).await?;
        self.db
            .exec("UPDATE patterns SET suppressed = $1 WHERE id = $2", vec![(on as i64).into(), pattern_id.into()])
            .await
    }
}

pub(crate) fn contains_word(text: &str, word: &str) -> bool {
    let (t, w) = (text.to_lowercase(), word.to_lowercase());
    t.match_indices(&w).any(|(i, _)| {
        let before = t[..i].chars().next_back().map_or(true, |c| !c.is_alphanumeric());
        let after = t[i + w.len()..].chars().next().map_or(true, |c| !c.is_alphanumeric());
        before && after
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn word_match() {
        assert!(super::contains_word("He went home.", "went"));
        assert!(!super::contains_word("He wentworth home.", "went"));
        assert!(super::contains_word("Two cats", "cats"));
    }
}
