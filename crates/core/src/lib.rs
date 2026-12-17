//! myPal core: every feature (check, mistake memory, common mistakes, improve, translate, goals,
//! settings/data) over GaussMeridian (LLM) and ChironDB (storage). Used by the `mypal` CLI and by
//! the background agent's local API.

pub mod chiron;
pub mod config;
pub mod llm;
pub mod meridian;
pub mod secrets;
pub mod text;

mod check;
mod data;
mod goals;
mod memory;
mod patterns;
pub mod writing;

pub use check::{fix_all, fix_one, ignore_key, Span};

#[cfg(test)]
mod props;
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
    pub llm: meridian::Meridian,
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
    /// Load config and the Meridian key (Keychain, or `MYPAL_MERIDIAN_KEY`).
    pub fn load() -> Result<Self> {
        let cfg = config::Config::load()?;
        let key = secrets::get(&secrets::meridian_account(&cfg.meridian_url));
        Ok(Self::with(cfg, key))
    }

    /// Rebuild clients after a settings change (endpoints, models).
    pub fn reload(&mut self) {
        let key = secrets::get(&secrets::meridian_account(&self.cfg.meridian_url));
        *self = Self::with(self.cfg.clone(), key);
    }

    pub fn with(cfg: config::Config, key: Option<String>) -> Self {
        let db = chiron::Chiron::new(&cfg.chirondb_url);
        let llm = meridian::Meridian::new(&cfg.meridian_url, key, &cfg.chat_model, &cfg.embed_model);
        Self { cfg, db, llm }
    }
}
