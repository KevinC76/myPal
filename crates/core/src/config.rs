use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// User settings (F7). Secrets are not here: they live in the Keychain (see `secrets`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// "bundled" (compose stack on this Mac) or "remote" (same stack on another host).
    pub mode: String,
    pub meridian_url: String,
    pub chirondb_url: String,
    /// Chat provider id from `provider::PRESETS` (F7-AC8).
    pub chat_provider: String,
    /// Chat base URL; empty = the preset's default.
    pub chat_url: String,
    pub chat_model: String,
    /// Embeddings provider id, chosen apart from chat (F7-AC9).
    pub embed_provider: String,
    pub embed_url: String,
    pub embed_model: String,
    /// Set by `init`: the embeddings the stored vectors were built with (provider|url|model).
    pub embed_id: String,
    /// Set by `init` from the embedding model; collections are created with it.
    pub embed_dim: usize,
    /// Set by `init`: true when Meridian answers from its mock provider (no real LLM).
    pub demo_mode: bool,
    /// Languages the user writes in (detection hint).
    pub languages: Vec<String>,
    /// Enabled check categories.
    pub categories: Vec<String>,
    /// Bundle ids the agent never reads.
    pub denylist: Vec<String>,
    pub debounce_ms: u64,
    pub paused: bool,
    /// Tab accepts the suggestion nearest the caret (the agent swallows that Tab).
    pub tab_accepts: bool,
    /// After a sentence passes the check, suggest a clearer, more effective version of it.
    pub suggest_sentences: bool,
    /// After the check, suggest stronger words for correct but weak ones (F1-AC12).
    pub suggest_words: bool,
    /// Rule similarity from which the model is asked whether a mistake joins a pattern (0.82+ joins directly).
    pub pattern_threshold: f32,
}

pub const CATEGORIES: [&str; 5] = ["spelling", "grammar", "word_choice", "punctuation", "style"];

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: "bundled".into(),
            meridian_url: "http://127.0.0.1:8000".into(),
            chirondb_url: "http://127.0.0.1:7401".into(),
            chat_provider: "meridian".into(),
            chat_url: String::new(),
            chat_model: "gpt-4o-mini".into(),
            embed_provider: "meridian".into(),
            embed_url: String::new(),
            embed_model: "text-embedding-3-small".into(),
            embed_id: String::new(),
            embed_dim: 0,
            demo_mode: false,
            languages: vec!["en".into(), "id".into()],
            categories: CATEGORIES.iter().map(|s| s.to_string()).collect(),
            denylist: [
                "com.1password.1password",
                "com.agilebits.onepassword7",
                "com.bitwarden.desktop",
                "com.apple.keychainaccess",
                "com.apple.Terminal",
                "com.googlecode.iterm2",
                "dev.warp.Warp-Stable",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            debounce_ms: 500,
            paused: false,
            tab_accepts: true,
            suggest_sentences: true,
            suggest_words: true,
            pattern_threshold: 0.70,
        }
    }
}

/// `$MYPAL_HOME`, else `~/Library/Application Support/mypal` (macOS) or `%APPDATA%\mypal` (Windows).
pub fn home() -> PathBuf {
    std::env::var_os("MYPAL_HOME").map(PathBuf::from).unwrap_or_else(|| {
        #[cfg(windows)]
        return PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("mypal");
        #[cfg(not(windows))]
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join("Library/Application Support/mypal")
    })
}

impl Config {
    pub fn path() -> PathBuf {
        home().join("config.json")
    }

    pub fn load() -> Result<Self> {
        match std::fs::read_to_string(Self::path()) {
            Ok(s) => serde_json::from_str(&s).context("config.json is not valid"),
            Err(_) => Ok(Self::default()),
        }
    }

    pub fn save(&self) -> Result<()> {
        std::fs::create_dir_all(home())?;
        std::fs::write(Self::path(), serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    /// Set one field from a string (CLI `config set`, app settings).
    pub fn set(&mut self, key: &str, value: &str) -> Result<()> {
        let mut v = serde_json::to_value(&*self)?;
        let cur = v.get(key).with_context(|| format!("unknown setting {key}"))?;
        let new = match cur {
            serde_json::Value::String(_) => serde_json::Value::String(value.into()),
            serde_json::Value::Array(_) => serde_json::Value::Array(
                value.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).map(|s| s.into()).collect(),
            ),
            _ => serde_json::from_str(value).with_context(|| format!("bad value for {key}"))?,
        };
        if key.ends_with("_provider") && crate::provider::preset(value).is_none() {
            crate::user_bail!("unknown provider {value}");
        }
        if key == "embed_provider" && !crate::provider::preset(value).is_some_and(|p| p.embeddings) {
            crate::user_bail!("{value} has no embeddings API: pick another provider for embeddings");
        }
        if key == "languages" && new.as_array().is_some_and(|a| a.is_empty()) {
            crate::user_bail!("keep at least one language");
        }
        v[key] = new;
        *self = serde_json::from_value(v)?;
        Ok(())
    }

    /// The embeddings the stored vectors must match: changing any part re-embeds (F8-AC10).
    pub fn embed_identity(&self) -> String {
        format!("{}|{}|{}", self.embed_provider, self.embed_url.trim().trim_end_matches('/'), self.embed_model)
    }
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn home_is_under_appdata() {
        // The only test in this crate that reads or writes MYPAL_HOME or APPDATA.
        std::env::remove_var("MYPAL_HOME");
        std::env::set_var("APPDATA", r"C:\x");
        assert_eq!(super::home(), std::path::PathBuf::from(r"C:\x\mypal"));
    }

    #[test]
    fn checks_after_half_a_second_of_quiet_by_default() {
        assert_eq!(super::Config::default().debounce_ms, 500);
    }

    #[test]
    fn suggest_words_defaults_on_and_is_settable() {
        let old: super::Config = serde_json::from_str(r#"{"debounce_ms": 500}"#).unwrap();
        assert!(old.suggest_words);
        let mut c = super::Config::default();
        c.set("suggest_words", "false").unwrap();
        assert!(!c.suggest_words);
    }

    #[test]
    fn old_config_uses_meridian_and_providers_are_checked() {
        let old: super::Config = serde_json::from_str(r#"{"chat_model": "gemini-3.5-flash-lite"}"#).unwrap();
        assert_eq!((old.chat_provider.as_str(), old.embed_provider.as_str(), old.chat_url.as_str()), ("meridian", "meridian", ""));
        let mut c = super::Config::default();
        c.set("chat_provider", "anthropic").unwrap();
        assert!(c.set("chat_provider", "nope").is_err());
        assert!(c.set("embed_provider", "deepseek").unwrap_err().to_string().contains("no embeddings"));
        assert!(c.set("languages", "").is_err());
        c.set("languages", "en,zh,ja").unwrap();
        assert_eq!(c.languages, ["en", "zh", "ja"]);
    }
}
