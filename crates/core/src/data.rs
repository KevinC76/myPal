//! First run (schema + Meridian bootstrap, re-embed on an embeddings change, F8-AC3/5/10), status, delete (F7-AC4), export/import (F7-AC6).
use crate::{
    chiron::{RowExt, P},
    memory::{row_to_mistake, PATTERNS, SENTENCES},
    secrets, Pal,
};
use anyhow::Result;
use serde_json::{json, Map, Value};

/// What the user can do when ChironDB is down (F10-AC7).
pub const CHIRON_FIX: &str = "restart myPal (it starts its own ChironDB), or run: docker compose up -d chirondb";

/// What the user can do when the AI provider is down (F10-AC7).
pub fn llm_fix(uses_meridian: bool) -> &'static str {
    if uses_meridian {
        "start Meridian (docker compose up -d meridian), or choose another provider in Settings"
    } else {
        "check the provider URL and API key in Settings"
    }
}

const TABLES: [(&str, &str); 6] = [
    ("mistakes", "id TEXT PRIMARY KEY, ts INTEGER, lang TEXT, category TEXT, original TEXT, correction TEXT, sentence TEXT, corrected_sentence TEXT, explanation TEXT, app TEXT, outcome TEXT, pattern_id TEXT"),
    ("patterns", "id TEXT PRIMARY KEY, lang TEXT, category TEXT, label TEXT, description TEXT, created INTEGER, suppressed INTEGER"),
    ("goals", "id TEXT PRIMARY KEY, text TEXT, lang TEXT, target_date TEXT, created INTEGER"),
    ("goal_patterns", "id TEXT PRIMARY KEY, goal_id TEXT, pattern_id TEXT, due INTEGER, interval_days INTEGER"),
    ("drills", "id TEXT PRIMARY KEY, goal_id TEXT, pattern_id TEXT, kind TEXT, prompt TEXT, choices TEXT, answer TEXT, ts INTEGER, result INTEGER, response TEXT"),
    // A pattern the user checked off as mastered (id = pattern id); a new mistake of it removes the row.
    ("mastered", "id TEXT PRIMARY KEY, ts INTEGER"),
];

fn to_param(v: &Value) -> P {
    match v {
        Value::Number(n) if n.is_i64() => P::I(n.as_i64().unwrap()),
        Value::Number(n) => P::F(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => P::T(s.clone()),
        other => P::T(other.to_string()),
    }
}

/// Whether `init` must rebuild the vector collections (F8-AC10): the embedding size differs from
/// the config (`cfg_dim`, 0 = never set) or from a stored collection, or the embeddings that built
/// them (`cfg_id`, provider|url|model) changed. An empty `cfg_id` predates the record: kept.
pub fn needs_rebuild(new_dim: usize, cfg_dim: usize, stored: &[usize], new_id: &str, cfg_id: &str) -> bool {
    [cfg_dim].iter().filter(|&&d| d != 0).chain(stored).any(|&d| d != new_dim) || (!cfg_id.is_empty() && cfg_id != new_id)
}

impl Pal {
    /// Idempotent first run: Meridian key (Keychain, when used), embedding size, demo-mode probe, schema.
    pub async fn init(&mut self) -> Result<Value> {
        self.db.health().await?;
        self.llm.health().await?;
        let mut bootstrapped = false;
        if self.llm.uses_meridian() && !self.llm.has_key() {
            let key = self.llm.bootstrap().await?;
            secrets::set(&secrets::meridian_account(&self.cfg.meridian_url), &key)?;
            self.llm.set_meridian_key(key);
            bootstrapped = true;
        }
        let dim = self.llm.embed("dimension probe").await?.len();
        let cols = self.db.collection_dims().await?;
        let stored: Vec<usize> = [PATTERNS, SENTENCES].iter().filter_map(|c| cols.get(*c).copied()).collect();
        let id = self.cfg.embed_identity();
        // Vectors are derived from the tables (rule text, corrected sentences), so a new size or a
        // new embedding model rebuilds them from there; no mistake, pattern or goal is touched.
        // shortcut: not atomic; a mistake recorded while the collections are rebuilt goes to the
        // offline queue. Lock the store if that ever matters.
        let rebuild = needs_rebuild(dim, self.cfg.embed_dim, &stored, &id, &self.cfg.embed_id);
        if rebuild {
            for c in [PATTERNS, SENTENCES].into_iter().filter(|c| cols.contains_key(*c)) {
                self.db.drop_collection(c).await?;
            }
        }
        self.cfg.embed_dim = dim;
        let pong = self.llm.chat("Follow the instruction exactly.", "Reply with exactly the word PONG.", 0.0).await?;
        self.cfg.demo_mode = !pong.to_uppercase().contains("PONG");
        self.apply_schema().await?;
        // Pattern vectors hold each rule's embedding; refresh them (cheap at one user's scale) so a
        // changed embedding model or an older vector format never mislinks new mistakes.
        for p in self.db.query("SELECT id, lang, category, label, description FROM patterns", vec![]).await? {
            let doc = crate::memory::rule_doc(&p.s("description"), &p.s("label"));
            self.upsert_pattern_vector(&p.s("id"), &p.s("lang"), &p.s("category"), &doc).await?;
        }
        let mut reembedded = 0;
        if rebuild {
            for row in self.db.query("SELECT * FROM mistakes WHERE outcome <> 'dismissed'", vec![]).await? {
                self.upsert_sentence(&row_to_mistake(&row)).await?;
                reembedded += 1;
            }
        }
        // Recorded only once every vector is rebuilt: a failed run is redone by the next `init`.
        self.cfg.embed_id = id;
        self.cfg.save()?;
        Ok(json!({"bootstrapped_meridian": bootstrapped, "embed_dim": dim, "demo_mode": self.cfg.demo_mode, "reembedded": reembedded}))
    }

    /// Tables, plus the collections once the embedding size is known. Needs ChironDB only, so the
    /// views load before an AI provider is set up. Idempotent.
    pub async fn apply_schema(&self) -> Result<()> {
        let stmts: Vec<String> = TABLES.iter().map(|(t, cols)| format!("CREATE TABLE IF NOT EXISTS {t} ({cols})")).collect();
        self.db.batch(&stmts.iter().map(|s| (s.as_str(), vec![])).collect::<Vec<_>>()).await?;
        if self.cfg.embed_dim != 0 {
            for (col, text) in [(PATTERNS, false), (SENTENCES, true)] {
                self.db.create_collection(col, self.cfg.embed_dim, text).await?;
            }
        }
        Ok(())
    }

    /// Stack health and counts (F8-AC2). Never fails: errors are reported in the value.
    pub async fn status(&self) -> Value {
        let chirondb = match self.db.health().await {
            Ok(v) => json!({"ok": true, "version": v}),
            Err(e) => json!({"ok": false, "error": e.to_string(), "fix": CHIRON_FIX}),
        };
        let fix = llm_fix(self.llm.uses_meridian());
        let mut llm = json!({"ok": true, "chat_provider": self.llm.chat.provider, "embed_provider": self.llm.embed.provider});
        if let Err(e) = self.llm.health().await {
            llm["ok"] = false.into();
            llm["error"] = format!("{e:#}").into();
            llm["fix"] = fix.into();
        }
        let mut counts = Map::new();
        // Patterns as `patterns --all` lists them: those with at least one remembered mistake.
        for (t, sql) in [
            ("mistakes", "SELECT COUNT(*) AS n FROM mistakes"),
            ("patterns", "SELECT COUNT(DISTINCT pattern_id) AS n FROM mistakes WHERE outcome <> 'dismissed'"),
            ("goals", "SELECT COUNT(*) AS n FROM goals"),
        ] {
            if let Ok(r) = self.db.query(sql, vec![]).await {
                counts.insert(t.into(), r.first().map(|r| r.i("n")).unwrap_or(0).into());
            }
        }
        json!({
            "mode": self.cfg.mode, "chirondb": chirondb, "llm": llm,
            "llm_key": self.llm.has_key(), "demo_mode": self.cfg.demo_mode,
            "embed_dim": self.cfg.embed_dim, "counts": counts, "queued": self.queued(),
            "paused": self.cfg.paused,
        })
    }

    /// Returns how many were deleted: 0 when there is no such mistake.
    pub async fn delete_mistake(&self, id: &str) -> Result<usize> {
        let found = self.db.exists("mistakes", id).await?;
        self.db.delete_where(SENTENCES, json!({"mistake_id": id})).await?;
        self.db.exec("DELETE FROM mistakes WHERE id = $1", vec![id.into()]).await?;
        Ok(found as usize)
    }

    /// A goal with its drills. The mistakes and patterns it was built from stay.
    pub async fn delete_goal(&self, id: &str) -> Result<usize> {
        let found = self.db.exists("goals", id).await?;
        self.db
            .batch(&[
                ("DELETE FROM drills WHERE goal_id = $1", vec![id.into()]),
                ("DELETE FROM goal_patterns WHERE goal_id = $1", vec![id.into()]),
                ("DELETE FROM goals WHERE id = $1", vec![id.into()]),
            ])
            .await?;
        Ok(found as usize)
    }

    pub async fn delete_pattern(&self, id: &str) -> Result<usize> {
        let found = self.db.exists("patterns", id).await?;
        self.db.delete_where(SENTENCES, json!({"pattern_id": id})).await?;
        self.db.delete_where(PATTERNS, json!({"pattern_id": id})).await?;
        self.db
            .batch(&[
                ("DELETE FROM mistakes WHERE pattern_id = $1", vec![id.into()]),
                ("DELETE FROM goal_patterns WHERE pattern_id = $1", vec![id.into()]),
                ("DELETE FROM drills WHERE pattern_id = $1", vec![id.into()]),
                ("DELETE FROM mastered WHERE id = $1", vec![id.into()]),
                ("DELETE FROM patterns WHERE id = $1", vec![id.into()]),
            ])
            .await?;
        Ok(found as usize)
    }

    /// Delete mistakes with `from <= ts < to` (unix seconds). Returns how many.
    pub async fn delete_range(&self, from: i64, to: i64) -> Result<usize> {
        let ids = self.db.query("SELECT id FROM mistakes WHERE ts >= $1 AND ts < $2", vec![from.into(), to.into()]).await?;
        for r in &ids {
            self.delete_mistake(&r.s("id")).await?;
        }
        Ok(ids.len())
    }

    /// Wipe everything and recreate empty storage. The Meridian key is kept.
    pub async fn delete_all(&self) -> Result<()> {
        for (t, _) in TABLES {
            let _ = self.db.exec(&format!("DROP TABLE {t}"), vec![]).await;
        }
        for c in [PATTERNS, SENTENCES] {
            let _ = self.db.drop_collection(c).await;
        }
        let _ = std::fs::remove_file(crate::memory::queue_path());
        self.apply_schema().await
    }

    pub async fn export(&self) -> Result<Value> {
        let mut out = Map::new();
        for (t, _) in TABLES {
            out.insert(t.into(), Value::Array(self.db.query(&format!("SELECT * FROM {t}"), vec![]).await?.into_iter().map(Value::Object).collect()));
        }
        out.insert("format".into(), "mypal-export-1".into());
        Ok(Value::Object(out))
    }

    /// Import an export: rows are inserted (existing ids skipped) and vectors rebuilt with the
    /// current embedding model, so data moves between bundled and remote mode.
    pub async fn import(&self, data: &Value) -> Result<usize> {
        if data["format"] != "mypal-export-1" {
            crate::user_bail!("not a myPal export");
        }
        let mut n = 0;
        for (t, _) in TABLES {
            for row in data[t].as_array().into_iter().flatten().filter_map(|r| r.as_object()) {
                let id = row.get("id").and_then(|v| v.as_str()).unwrap_or("");
                if !self.db.query(&format!("SELECT id FROM {t} WHERE id = $1"), vec![id.into()]).await?.is_empty() {
                    continue;
                }
                let cols: Vec<&String> = row.keys().collect();
                let marks: Vec<String> = (1..=cols.len()).map(|i| format!("${i}")).collect();
                let sql = format!("INSERT INTO {t} ({}) VALUES ({})", cols.iter().map(|c| c.as_str()).collect::<Vec<_>>().join(", "), marks.join(","));
                self.db.exec(&sql, row.values().map(to_param).collect()).await?;
                n += 1;
                if t == "patterns" {
                    let doc = crate::memory::rule_doc(&row.s("description"), &row.s("label"));
                    self.upsert_pattern_vector(id, &row.s("lang"), &row.s("category"), &doc).await?;
                }
                if t == "mistakes" {
                    let m = row_to_mistake(row);
                    if m.outcome != "dismissed" {
                        self.upsert_sentence(&m).await?;
                    }
                }
            }
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::{llm_fix, CHIRON_FIX};

    #[test]
    fn status_fix_texts_point_to_settings() {
        assert!(llm_fix(false).contains("Settings"));
        assert!(llm_fix(true).contains("Settings") && llm_fix(true).contains("docker compose up -d meridian"));
        assert!(CHIRON_FIX.contains("restart myPal") && CHIRON_FIX.contains("docker compose up -d chirondb"));
    }

    #[test]
    fn embedding_change_rebuilds() {
        use super::needs_rebuild as r;
        let id = "meridian||text-embedding-3-small";
        assert!(!r(768, 0, &[], id, "")); // first run
        assert!(!r(768, 768, &[768, 768], id, id));
        assert!(!r(1024, 1024, &[1024, 1024], id, "")); // store built before embed_id existed
        assert!(r(768, 1024, &[1024, 1024], id, id)); // new size
        assert!(r(768, 0, &[1024], id, "")); // new MYPAL_HOME over an old store
        assert!(r(768, 768, &[768, 1024], id, id)); // one collection left at the old size
        assert!(r(1024, 1024, &[1024, 1024], "ollama||qwen3-embedding", id)); // same size, other model
    }
}
