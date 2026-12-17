//! First run (schema + Meridian bootstrap, F8-AC3/5), status, delete (F7-AC4), export/import (F7-AC6).
use crate::{
    chiron::{RowExt, P},
    memory::{row_to_mistake, PATTERNS, SENTENCES},
    secrets, Pal,
};
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};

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

/// What `init` does with the vector collections when the embedding size is `new`.
pub enum DimAction {
    Keep,
    /// The store holds no data: drop the collections and create them at the new size.
    Rebuild,
    /// Data was built with another size: refuse, changing nothing. The message says how to recover.
    Refuse(String),
}

/// `cfg_dim` is the size in the config (0 = never set), `stored` the sizes of the existing
/// collections, `empty` whether the store holds no mistakes, patterns or goals (F8-AC10), `queue`
/// the offline queue's path when mistakes wait in it.
pub fn dim_action(new: usize, cfg_dim: usize, stored: &[usize], empty: bool, queue: Option<&str>) -> DimAction {
    let Some(&old) = [cfg_dim].iter().filter(|&&d| d != 0).chain(stored).find(|&&d| d != new) else { return DimAction::Keep };
    if empty {
        return DimAction::Rebuild;
    }
    // `delete all` also removes the offline queue (it is user data), so queued mistakes are moved
    // aside for the recovery and delivered at the new size after it.
    let (aside, back) = match queue {
        Some(q) => (format!(" && mv \"{q}\" \"{q}.keep\""), format!(" && cat \"{q}.keep\" >> \"{q}\" && rm \"{q}.keep\" && mypal flush")),
        None => Default::default(),
    };
    DimAction::Refuse(format!(
        "embedding size changed from {old} to {new}. Your data was built with {old}. Run: mypal export > backup.json{aside} && mypal delete all --yes && mypal init && mypal import backup.json{back}"
    ))
}

impl Pal {
    /// No mistakes, patterns or goals (a table that does not exist yet counts as empty).
    async fn store_empty(&self) -> Result<bool> {
        for t in ["mistakes", "patterns", "goals"] {
            match self.db.query(&format!("SELECT COUNT(*) AS n FROM {t}"), vec![]).await {
                Ok(r) if r.first().map(|r| r.i("n")).unwrap_or(0) > 0 => return Ok(false),
                Err(e) if !e.to_string().contains("undefined_table") => return Err(e),
                _ => {}
            }
        }
        Ok(true)
    }

    /// Idempotent first run: Meridian key (Keychain), embedding size, demo-mode probe, schema.
    pub async fn init(&mut self) -> Result<Value> {
        self.db.health().await?;
        self.llm.health().await?;
        let mut bootstrapped = false;
        if !self.llm.has_key() {
            let key = self.llm.bootstrap().await?;
            secrets::set(&secrets::meridian_account(&self.cfg.meridian_url), &key)?;
            self.llm.set_key(key);
            bootstrapped = true;
        }
        let dim = self.llm.embed("dimension probe").await?.len();
        // Checked against the config and the collections themselves, before anything is written.
        let cols = self.db.collection_dims().await?;
        let stored: Vec<usize> = [PATTERNS, SENTENCES].iter().filter_map(|c| cols.get(*c).copied()).collect();
        let queued = (self.queued() > 0).then(|| crate::memory::queue_path().display().to_string());
        let rebuild = match dim_action(dim, self.cfg.embed_dim, &stored, self.store_empty().await?, queued.as_deref()) {
            DimAction::Keep => false,
            DimAction::Rebuild => true,
            DimAction::Refuse(msg) => bail!(msg),
        };
        // Dropped right after the emptiness check, before the model call, so the gap stays short.
        // shortcut: not atomic; a mistake recorded inside that gap is lost. Lock the store if that ever matters.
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
        self.cfg.save()?;
        Ok(json!({"bootstrapped_meridian": bootstrapped, "embed_dim": dim, "demo_mode": self.cfg.demo_mode}))
    }

    async fn apply_schema(&self) -> Result<()> {
        let stmts: Vec<String> = TABLES.iter().map(|(t, cols)| format!("CREATE TABLE IF NOT EXISTS {t} ({cols})")).collect();
        self.db.batch(&stmts.iter().map(|s| (s.as_str(), vec![])).collect::<Vec<_>>()).await?;
        for (col, text) in [(PATTERNS, false), (SENTENCES, true)] {
            self.db.create_collection(col, self.cfg.embed_dim, text).await?;
        }
        Ok(())
    }

    /// Stack health and counts (F8-AC2). Never fails: errors are reported in the value.
    pub async fn status(&self) -> Value {
        let chirondb = match self.db.health().await {
            Ok(v) => json!({"ok": true, "version": v}),
            Err(e) => json!({"ok": false, "error": e.to_string(), "fix": "docker compose up -d chirondb"}),
        };
        let meridian = match self.llm.health().await {
            Ok(()) => json!({"ok": true}),
            Err(e) => json!({"ok": false, "error": e.to_string(), "fix": "docker compose up -d meridian"}),
        };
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
            "mode": self.cfg.mode, "chirondb": chirondb, "meridian": meridian,
            "meridian_key": self.llm.has_key(), "demo_mode": self.cfg.demo_mode,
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
                        let v = self.llm.embed(&m.corrected_sentence).await?;
                        self.db.upsert(SENTENCES, &m.id, &v, json!({"text": m.corrected_sentence, "lang": m.lang, "category": m.category, "pattern_id": m.pattern_id, "mistake_id": m.id})).await?;
                    }
                }
            }
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn embedding_size_change() {
        use super::{dim_action, DimAction::*};
        assert!(matches!(dim_action(768, 0, &[], true, None), Keep)); // first run
        assert!(matches!(dim_action(768, 0, &[], false, None), Keep));
        assert!(matches!(dim_action(768, 768, &[768, 768], false, None), Keep));
        assert!(matches!(dim_action(768, 1024, &[1024, 1024], true, None), Rebuild));
        assert!(matches!(dim_action(768, 0, &[1024], true, None), Rebuild)); // new MYPAL_HOME, empty store
        let Refuse(msg) = dim_action(768, 0, &[1024], false, None) else { panic!() };
        assert!(msg.contains("1024") && msg.contains("768") && msg.contains("mypal export") && msg.contains("delete all --yes") && msg.contains("mypal import"));
        let Refuse(msg) = dim_action(768, 1024, &[], false, None) else { panic!() };
        assert!(msg.contains("from 1024 to 768"));
        assert!(matches!(dim_action(768, 768, &[768, 1024], false, None), Refuse(_))); // one collection left at the old size
        assert!(!msg.contains("queue"));
        // Mistakes waiting in the offline queue: `delete all` removes the queue, so the recovery
        // moves it aside first, puts it back after the import and delivers it at the new size.
        let Refuse(msg) = dim_action(768, 0, &[1024], false, Some("/h/queue.jsonl")) else { panic!() };
        let at = |s: &str| msg.find(s).unwrap_or_else(|| panic!("{s} missing: {msg}"));
        assert!(at("mypal export") < at(r#"mv "/h/queue.jsonl" "/h/queue.jsonl.keep""#));
        assert!(at(r#"mv "/h/queue.jsonl""#) < at("delete all --yes"));
        assert!(at("mypal import") < at(r#"cat "/h/queue.jsonl.keep" >> "/h/queue.jsonl""#));
        assert!(at(">> \"/h/queue.jsonl\"") < at("mypal flush"));
    }
}
