//! myPal core: every feature (check, mistake memory, common mistakes, improve, translate, goals,
//! settings/data) over GaussMeridian or any OpenAI-compatible provider (LLM) and ChironDB (storage). Used by the `mypal` CLI and by
//! the background agent's local API.

pub mod chiron;
pub mod config;
pub mod llm;
pub mod provider;
pub mod secrets;
pub mod text;

mod check;
mod data;
mod goals;
mod memory;
mod patterns;
pub mod writing;

pub use check::{fix_all, fix_one, ignore_key, languages, Span};

#[cfg(test)]
mod props;
pub use data::CHIRON_FIX;
pub use goals::{Drill, Goal};
pub use memory::{Mistake, OUTCOMES};
pub use patterns::{Example, PatternStat};

use anyhow::Result;

/// An error caused by the caller's input (a bad value, an unknown id): the local API answers 400.
#[derive(Debug)]
pub struct UserError(pub String);

impl std::fmt::Display for UserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UserError {}

/// `bail!` for a [`UserError`].
#[macro_export]
macro_rules! user_bail {
    ($($t:tt)*) => { return Err($crate::UserError(format!($($t)*)).into()) };
}

/// The app: configuration plus clients for both backends.
pub struct Pal {
    pub cfg: config::Config,
    pub db: chiron::Chiron,
    pub llm: provider::Llm,
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..16].to_string()
}

impl Pal {
    /// Load config and the provider keys (Keychain, or `MYPAL_MERIDIAN_KEY` / `MYPAL_LLM_KEY`).
    pub fn load() -> Result<Self> {
        Ok(Self::with(config::Config::load()?))
    }

    /// Rebuild clients after a settings change (endpoints, providers, models, keys).
    pub fn reload(&mut self) {
        *self = Self::with(self.cfg.clone());
    }

    pub fn with(cfg: config::Config) -> Self {
        let db = chiron::Chiron::new(&cfg.chirondb_url);
        let llm = provider::Llm::new(&cfg);
        Self { cfg, db, llm }
    }
}
