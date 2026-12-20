//! myPal agent: runs in the background (LaunchAgent). Watches the focused text field through the
//! Accessibility API, checks what the user just wrote, underlines mistakes, remembers them, and
//! serves the local API + UI for the desktop app on 127.0.0.1.
//!
//! `MYPAL_HEADLESS=1` runs only the API (CI, servers, tests without Accessibility access).
mod api;
mod sidecar;
#[cfg(target_os = "macos")]
mod ax;
#[cfg(target_os = "macos")]
mod ui;

use mypal_core::{config::home, Pal, Span};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

pub struct Shared {
    pub pal: tokio::sync::RwLock<Pal>,
    pub token: String,
    pub ui_dir: PathBuf,
    pub ui: Mutex<UiState>,
    pub inflight: AtomicUsize,
    /// mtime of config.json when last loaded: another process (`mypal config set`) may change it.
    pub cfg_seen: Mutex<Option<std::time::SystemTime>>,
    /// The bundled ChironDB when this agent started it (never one it found already running).
    pub chirondb: Mutex<Option<std::process::Child>>,
}

impl Shared {
    /// Reload settings if config.json changed since we last read it (cheap: one stat call).
    pub async fn refresh_config(&self) {
        let now = std::fs::metadata(mypal_core::config::Config::path()).and_then(|m| m.modified()).ok();
        if *self.cfg_seen.lock().unwrap() == now {
            return;
        }
        if let Ok(cfg) = mypal_core::config::Config::load() {
            let mut pal = self.pal.write().await;
            pal.cfg = cfg;
            pal.reload();
        }
        *self.cfg_seen.lock().unwrap() = now;
    }

    /// Stop the ChironDB this agent started (none if it reused one) and keep the health loop from
    /// starting another. Blocks up to 10 s: call it from a blocking context.
    pub fn stop_chirondb(&self) {
        sidecar::STOPPING.store(true, Ordering::SeqCst);
        let child = self.chirondb.lock().unwrap().take();
        if let Some(mut c) = child {
            sidecar::stop(&mut c);
        }
    }
}

/// Results handed from async tasks to the main (AppKit) thread, which polls them.
#[derive(Default)]
pub struct UiState {
    pub results: Vec<CheckResult>,
    pub rewrites: Option<(u64, Vec<String>)>,
    pub status_line: String,
    pub stack_ok: bool,
    /// Why the last background check failed (cleared by the next success): typing has no error view.
    pub check_error: Option<String>,
    /// What the agent sees right now (GET /api/agent): permission, app, marks and their rects.
    pub agent: serde_json::Value,
    /// Card actions requested over the API (automation/tests): (action, index).
    pub actions: Vec<(String, usize)>,
}

pub struct CheckResult {
    pub gen: u64,
    pub sentence: String,
    pub spans: Vec<Span>,
    /// UTF-16 offset of the checked text in the field when known (hotkey on a selection).
    pub base: Option<usize>,
}

/// Per-install API token, created once, readable only by the user.
fn token() -> anyhow::Result<String> {
    let p = home().join("api-token");
    if let Ok(t) = std::fs::read_to_string(&p) {
        if t.trim().len() >= 32 {
            return Ok(t.trim().to_string());
        }
    }
    std::fs::create_dir_all(home())?;
    let t = random_hex()?;
    std::fs::write(&p, &t)?;
    // On Windows the per-user %APPDATA% ACL already keeps other users out.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(t)
}

/// Two v4 UUIDs from the OS random source, as 64 hex chars (244 random bits). Works on every OS.
fn random_hex() -> anyhow::Result<String> {
    Ok(format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple()))
}

/// `$MYPAL_UI_DIR`, else `app/dist` found next to or above the executable (repo checkout),
/// else the app bundle's Resources, else `dist` next to the executable (Windows install layout).
fn ui_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("MYPAL_UI_DIR") {
        return d.into();
    }
    let exe = std::env::current_exe().unwrap_or_default();
    for dir in exe.ancestors().skip(1) {
        let cand = dir.join("app/dist");
        if cand.join("index.html").exists() {
            return cand;
        }
        let res = dir.join("Resources/dist");
        if res.join("index.html").exists() {
            return res;
        }
        let beside = dir.join("dist");
        if beside.join("index.html").exists() {
            return beside;
        }
    }
    PathBuf::from("app/dist")
}

fn main() -> anyhow::Result<()> {
    let pal = Pal::load()?;
    let chirondb = sidecar::ensure_chirondb(&pal.cfg.chirondb_url);
    let shared = Arc::new(Shared {
        pal: tokio::sync::RwLock::new(pal),
        token: token()?,
        ui_dir: ui_dir(),
        ui: Mutex::new(UiState { status_line: "Starting…".into(), ..Default::default() }),
        inflight: AtomicUsize::new(0),
        cfg_seen: Mutex::new(std::fs::metadata(mypal_core::config::Config::path()).and_then(|m| m.modified()).ok()),
        chirondb: Mutex::new(chirondb),
    });
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    // SIGTERM (kill, logout) skips Quit: stop the ChironDB this agent started, or it outlives us.
    #[cfg(unix)]
    {
        let s = shared.clone();
        rt.spawn(async move {
            if let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                term.recv().await;
                let _ = tokio::task::spawn_blocking(move || s.stop_chirondb()).await;
                std::process::exit(0);
            }
        });
    }
    let port: u16 = std::env::var("MYPAL_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(7410);
    // Tables before the API answers: a view that loads the moment the window opens would otherwise
    // meet "table mistakes does not exist". A ChironDB that is down is left to the health loop.
    let schema = rt.block_on(async { tokio::time::timeout(std::time::Duration::from_secs(10), shared.pal.read().await.apply_schema()).await });
    if !matches!(schema, Ok(Ok(()))) {
        eprintln!("myPal agent: schema not applied yet, the health loop retries");
    }
    let listener = rt.block_on(tokio::net::TcpListener::bind(("127.0.0.1", port)))?;
    eprintln!("myPal agent: http://127.0.0.1:{port} (UI from {})", shared.ui_dir.display());
    let app = api::router(shared.clone());
    rt.spawn(async move { axum::serve(listener, app).await });
    rt.spawn(health_loop(shared.clone()));
    // Only macOS has the Accessibility UI; every other OS serves the API only.
    if cfg!(not(target_os = "macos")) || std::env::var("MYPAL_HEADLESS").is_ok_and(|v| v == "1") {
        shared.ui.lock().unwrap().agent = serde_json::json!({"headless": true, "platform": std::env::consts::OS});
        rt.block_on(async { tokio::signal::ctrl_c().await.ok() });
        shared.stop_chirondb();
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    ui::run(shared, rt.handle().clone());
    Ok(())
}

/// Stack health for the menu bar (F8-AC2), and delivery of the offline queue (F2-AC3).
async fn health_loop(s: Arc<Shared>) {
    let mut ready = None; // the ChironDB URL whose schema exists
    loop {
        s.refresh_config().await;
        {
            // Before `status`, which can wait on the AI provider.
            let pal = s.pal.read().await;
            if ready.as_ref() != Some(&pal.cfg.chirondb_url) && pal.apply_schema().await.is_ok() {
                ready = Some(pal.cfg.chirondb_url.clone());
            }
        }
        let st = s.pal.read().await.status().await;
        let chiron = st["chirondb"]["ok"] == true;
        let meridian = st["llm"]["ok"] == true;
        if !chiron {
            ready = None; // it may come back empty
        }
        let line = match (chiron, meridian) {
            (true, true) if st["demo_mode"] == true => "Demo mode — no LLM provider configured".to_string(),
            (true, true) => format!("Stack OK · {} mistakes remembered", st["counts"]["mistakes"]),
            (false, _) => format!("ChironDB down — {}", mypal_core::CHIRON_FIX),
            (_, false) => format!("AI provider down — {}", st["llm"]["fix"].as_str().unwrap_or("check Settings")),
        };
        // Restart only a ChironDB this agent started and that exited. One it found running (Docker,
        // another agent) is never replaced: an empty store of ours would take its port.
        if !chiron && s.chirondb.lock().unwrap().as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_some()) {
            let url = s.pal.read().await.cfg.chirondb_url.clone();
            if let Ok(child) = tokio::task::spawn_blocking(move || sidecar::ensure_chirondb(&url)).await {
                // Shutdown sets STOPPING before it takes the child under this lock: check both together.
                let late = {
                    let mut slot = s.chirondb.lock().unwrap();
                    if sidecar::STOPPING.load(Ordering::SeqCst) {
                        child
                    } else {
                        *slot = child;
                        None
                    }
                };
                if let Some(mut c) = late {
                    let _ = tokio::task::spawn_blocking(move || sidecar::stop(&mut c)).await;
                }
            }
        }
        if chiron && meridian && st["queued"].as_u64().unwrap_or(0) > 0 {
            let _ = s.pal.read().await.flush_queue().await;
        }
        {
            let mut u = s.ui.lock().unwrap();
            u.status_line = line;
            u.stack_ok = chiron && meridian;
        }
        // Until the tables exist, try again soon: a view that failed on them is waiting.
        tokio::time::sleep(std::time::Duration::from_secs(if ready.is_some() { 5 } else { 1 })).await;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn token_is_64_hex() {
        // Only test in this crate that touches MYPAL_HOME; add a shared lock if another appears.
        let dir = std::env::temp_dir().join(format!("mypal-token-test-{}", std::process::id()));
        std::env::set_var("MYPAL_HOME", &dir);
        let (a, b) = (super::token().unwrap(), super::token().unwrap());
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
        assert_eq!(a, b);
    }
}
