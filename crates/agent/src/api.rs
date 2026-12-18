//! Local API for the desktop app, on 127.0.0.1 only. Every /api call needs the per-install token;
//! every request must name a loopback Host (blocks DNS rebinding). The app UI is served from `/`
//! with the token injected, so the Tauri window (or a browser) just opens this origin.
use crate::Shared;
use axum::{
    body::Body,
    extract::{Path, Query, Request, State},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use mypal_core::Span;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

type S = State<Arc<Shared>>;
type R = Result<Json<Value>, (StatusCode, Json<Value>)>;

/// Bad input is the caller's error: 400, never 500.
fn bad(msg: String) -> R {
    Err((StatusCode::BAD_REQUEST, Json(json!({"error": msg}))))
}

fn ok<T: serde::Serialize>(v: anyhow::Result<T>) -> R {
    v.map(|v| Json(serde_json::to_value(v).unwrap_or(Value::Null)))
        .map_err(|e| {
            let code = if e.is::<mypal_core::UserError>() { StatusCode::BAD_REQUEST } else { StatusCode::INTERNAL_SERVER_ERROR };
            (code, Json(json!({"error": format!("{e:#}")})))
        })
}

pub fn router(shared: Arc<Shared>) -> Router {
    let api = Router::new()
        .route("/status", get(status))
        .route("/agent", get(agent))
        .route("/agent/act", post(agent_act))
        .route("/init", post(init))
        .route("/check", post(check))
        .route("/record", post(record))
        .route("/suggest", post(suggest))
        .route("/words", post(words))
        .route("/mistakes", get(mistakes))
        .route("/patterns", get(patterns))
        .route("/patterns/{id}/examples", get(examples))
        .route("/patterns/{id}/suppress", post(suppress))
        .route("/patterns/{id}/master", post(master))
        .route("/improve", post(improve))
        .route("/translate", post(translate))
        .route("/alternatives", post(alternatives))
        .route("/goals", get(goals).post(add_goal))
        .route("/goals/{id}/drills", post(drills))
        .route("/goals/{id}/progress", get(progress))
        .route("/drills/{id}/answer", post(answer))
        .route("/config", get(config).put(set_config))
        .route("/providers", get(providers))
        .route("/providers/{id}/key", axum::routing::put(set_key).delete(delete_key))
        .route("/models", get(models))
        .route("/languages", get(languages))
        .route("/delete", post(delete))
        .route("/export", get(export))
        .route("/import", post(import))
        .route("/shutdown", post(shutdown))
        .route_layer(middleware::from_fn_with_state(shared.clone(), require_token));
    let ui_dir = shared.ui_dir.clone();
    Router::new()
        .nest("/api", api)
        .route("/", get(index))
        .fallback_service(tower_http::services::ServeDir::new(ui_dir))
        .layer(middleware::from_fn(loopback_host))
        .with_state(shared)
}

async fn loopback_host(req: Request, next: Next) -> Response {
    let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let name = host.rsplit_once(':').map_or(host, |(h, _)| h);
    if !matches!(name, "127.0.0.1" | "localhost" | "[::1]") {
        return (StatusCode::FORBIDDEN, "loopback only").into_response();
    }
    next.run(req).await
}

async fn require_token(State(s): S, req: Request, next: Next) -> Response {
    let given = req.headers().get("x-mypal-token").and_then(|h| h.to_str().ok());
    if given != Some(s.token.as_str()) {
        return (StatusCode::UNAUTHORIZED, Json(json!({"error": "missing or wrong x-mypal-token"}))).into_response();
    }
    s.refresh_config().await;
    next.run(req).await
}

async fn index(State(s): S) -> Response {
    match std::fs::read_to_string(s.ui_dir.join("index.html")) {
        Ok(html) => Html(html.replace("</head>", &format!("<meta name=\"mypal-token\" content=\"{}\"></head>", s.token))).into_response(),
        Err(_) => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::from("myPal UI not built: run `make app` (or `npm --prefix app run build`)"))
            .unwrap(),
    }
}

async fn status(State(s): S) -> Json<Value> {
    Json(s.pal.read().await.status().await)
}

/// Stop the ChironDB this agent started (none if it reused one), answer, then exit.
async fn shutdown(State(s): S) -> Json<Value> {
    crate::sidecar::STOPPING.store(true, std::sync::atomic::Ordering::SeqCst);
    let child = s.chirondb.lock().unwrap().take();
    if let Some(mut c) = child {
        let _ = tokio::task::spawn_blocking(move || crate::sidecar::stop(&mut c)).await;
    }
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        std::process::exit(0);
    });
    Json(json!({"ok": true}))
}

async fn agent(State(s): S) -> Json<Value> {
    Json(s.ui.lock().unwrap().agent.clone())
}

#[derive(Deserialize)]
struct Act {
    action: String,
    #[serde(default)]
    index: usize,
}

/// Drive the correction card without a mouse: open <mark index>, accept, dismiss, improve, tab,
/// badge (list every suggestion, as a click on the pal badge does), pick <index> (into the list
/// when it is open, else into the rewrites), close.
async fn agent_act(State(s): S, Json(b): Json<Act>) -> R {
    if !["open", "accept", "dismiss", "improve", "pick", "close", "tab", "badge"].contains(&b.action.as_str()) {
        return bad(format!("unknown action {}", b.action));
    }
    s.ui.lock().unwrap().actions.push((b.action.clone(), b.index));
    ok(Ok(json!({"queued": b.action})))
}

async fn init(State(s): S) -> R {
    ok(s.pal.write().await.init().await)
}

#[derive(Deserialize)]
struct Text {
    text: String,
}

async fn check(State(s): S, Json(b): Json<Text>) -> R {
    ok(s.pal.read().await.check(&b.text).await)
}

async fn suggest(State(s): S, Json(b): Json<Text>) -> R {
    ok(s.pal.read().await.better_sentence(&b.text).await.map(|s| json!({"suggestion": s})))
}

/// Better words (F1-AC12); the check runs first so a word never overlaps a mistake.
async fn words(State(s): S, Json(b): Json<Text>) -> R {
    let pal = s.pal.read().await;
    let res = async { pal.better_words(&b.text, &pal.check(&b.text).await?).await }.await;
    ok(res.map(|w| json!({"words": w})))
}

#[derive(Deserialize)]
struct Rec {
    span: Span,
    #[serde(default)]
    app: String,
    outcome: String,
}

async fn record(State(s): S, Json(b): Json<Rec>) -> R {
    ok(s.pal.read().await.record_or_queue(&b.span, &b.app, &b.outcome).await.map(|m| {
        m.map_or(json!({"queued": true}), |m| serde_json::to_value(m).unwrap_or_default())
    }))
}

#[derive(Deserialize)]
struct Lim {
    limit: Option<i64>,
}

async fn mistakes(State(s): S, Query(q): Query<Lim>) -> R {
    ok(s.pal.read().await.mistakes(q.limit.unwrap_or(50)).await)
}

#[derive(Deserialize)]
struct PQ {
    days: Option<i64>,
    lang: Option<String>,
    category: Option<String>,
    #[serde(default)]
    all: bool,
}

async fn patterns(State(s): S, Query(q): Query<PQ>) -> R {
    let lang = q.lang.filter(|l| !l.is_empty());
    let cat = q.category.filter(|c| !c.is_empty());
    ok(s.pal.read().await.patterns(q.days, lang.as_deref(), cat.as_deref(), q.all).await)
}

async fn examples(State(s): S, Path(id): Path<String>) -> R {
    ok(s.pal.read().await.examples(&id).await)
}

#[derive(Deserialize)]
struct On {
    on: bool,
}

async fn suppress(State(s): S, Path(id): Path<String>, Json(b): Json<On>) -> R {
    ok(s.pal.read().await.suppress(&id, b.on).await.map(|_| json!({"id": id, "suppressed": b.on})))
}

async fn master(State(s): S, Path(id): Path<String>, Json(b): Json<On>) -> R {
    ok(s.pal.read().await.master(&id, b.on).await.map(|_| json!({"id": id, "mastered": b.on})))
}

#[derive(Deserialize)]
struct Imp {
    text: String,
    tone: Option<String>,
}

async fn improve(State(s): S, Json(b): Json<Imp>) -> R {
    let tone = b.tone.as_deref().unwrap_or("neutral");
    if !mypal_core::writing::TONES.contains(&tone) {
        return bad(format!("tone must be one of {}", mypal_core::writing::TONES.join(", ")));
    }
    ok(s.pal.read().await.improve(&b.text, tone).await.map(|r| json!({"rewrites": r})))
}

#[derive(Deserialize)]
struct Tr {
    text: String,
    to: String,
    formality: Option<String>,
}

async fn translate(State(s): S, Json(b): Json<Tr>) -> R {
    let formality = b.formality.as_deref().unwrap_or("default");
    if !mypal_core::writing::LANGS.contains(&b.to.as_str()) {
        return bad(format!("unsupported target language {}", b.to));
    }
    if !["default", "formal", "informal"].contains(&formality) {
        return bad("formality must be default, formal or informal".into());
    }
    ok(s.pal.read().await.translate(&b.text, &b.to, formality).await)
}

#[derive(Deserialize)]
struct Alt {
    phrase: String,
    translation: String,
    to: String,
}

async fn alternatives(State(s): S, Json(b): Json<Alt>) -> R {
    if b.phrase.trim().is_empty() || !b.translation.to_lowercase().contains(&b.phrase.trim().to_lowercase()) {
        return bad(format!("\"{}\" is not part of the translation", b.phrase));
    }
    ok(s.pal.read().await.alternatives(&b.phrase, &b.translation, &b.to).await.map(|a| json!({"alternatives": a})))
}

async fn goals(State(s): S) -> R {
    ok(s.pal.read().await.goals().await)
}

#[derive(Deserialize)]
struct NewGoal {
    text: String,
    lang: String,
    #[serde(default)]
    target_date: String,
}

async fn add_goal(State(s): S, Json(b): Json<NewGoal>) -> R {
    ok(s.pal.read().await.add_goal(&b.text, &b.lang, &b.target_date).await)
}

#[derive(Deserialize)]
struct N {
    n: Option<usize>,
}

async fn drills(State(s): S, Path(id): Path<String>, Json(b): Json<N>) -> R {
    ok(s.pal.read().await.drills(&id, b.n.unwrap_or(3)).await)
}

async fn progress(State(s): S, Path(id): Path<String>) -> R {
    ok(s.pal.read().await.progress(&id).await)
}

#[derive(Deserialize)]
struct Ans {
    response: String,
}

async fn answer(State(s): S, Path(id): Path<String>, Json(b): Json<Ans>) -> R {
    ok(s.pal.read().await.answer(&id, &b.response).await)
}

/// The presets (F7-AC8) and whether each has a key; a key itself is never returned.
async fn providers(State(s): S) -> R {
    let url = s.pal.read().await.cfg.meridian_url.clone();
    let list: Vec<Value> = mypal_core::provider::PRESETS
        .iter()
        .map(|p| {
            let mut v = serde_json::to_value(p).unwrap_or_default();
            v["key_set"] = mypal_core::secrets::get(&mypal_core::provider::key_account(p.id, &url)).is_some().into();
            v
        })
        .collect();
    ok(Ok(list))
}

#[derive(Deserialize)]
struct Key {
    key: String,
}

/// Store a provider key in the Keychain, then rebuild the clients so it is used at once.
async fn set_key(State(s): S, Path(id): Path<String>, Json(b): Json<Key>) -> R {
    if mypal_core::provider::preset(&id).is_none() {
        return bad(format!("unknown provider {id}"));
    }
    let key = b.key.trim();
    if key.is_empty() {
        return bad("the key is empty".into());
    }
    let mut pal = s.pal.write().await;
    if let Err(e) = mypal_core::secrets::set(&mypal_core::provider::key_account(&id, &pal.cfg.meridian_url), key) {
        return bad(format!("{e:#}"));
    }
    pal.reload();
    ok(Ok(json!({"provider": id, "key_set": true})))
}

async fn delete_key(State(s): S, Path(id): Path<String>) -> R {
    if mypal_core::provider::preset(&id).is_none() {
        return bad(format!("unknown provider {id}"));
    }
    let mut pal = s.pal.write().await;
    mypal_core::secrets::delete(&mypal_core::provider::key_account(&id, &pal.cfg.meridian_url));
    pal.reload();
    ok(Ok(json!({"provider": id, "key_set": false})))
}

#[derive(Deserialize)]
struct ModelsOf {
    provider: String,
    #[serde(default)]
    url: String,
}

/// The models a provider lists, with its stored key, before it is saved as chat or embeddings
/// provider. A refusal is not an API error: the UI then takes a typed model id.
async fn models(State(s): S, Query(q): Query<ModelsOf>) -> R {
    if mypal_core::provider::preset(&q.provider).is_none() {
        return bad(format!("unknown provider {}", q.provider));
    }
    let meridian_url = s.pal.read().await.cfg.meridian_url.clone();
    let e = mypal_core::provider::Endpoint::resolve(&q.provider, &q.url, "", &meridian_url);
    match e.models().await {
        Ok(ids) => ok(Ok(json!({"ids": ids}))),
        Err(e) => ok(Ok(json!({"ids": [], "error": format!("{e:#}")}))),
    }
}

async fn languages() -> R {
    ok(Ok(mypal_core::languages()))
}

async fn config(State(s): S) -> R {
    ok(Ok(s.pal.read().await.cfg.clone()))
}

/// `{"setting": "value", ...}`; values are strings (lists comma-separated).
async fn set_config(State(s): S, Json(b): Json<serde_json::Map<String, Value>>) -> R {
    let mut pal = s.pal.write().await;
    let res: anyhow::Result<()> = (|| {
        for (k, v) in &b {
            let v = match v {
                Value::String(s) => s.clone(),
                Value::Array(a) => a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(","),
                other => other.to_string(),
            };
            pal.cfg.set(k, &v)?;
        }
        pal.cfg.save()
    })();
    if res.is_ok() {
        pal.reload();
        *s.cfg_seen.lock().unwrap() =
            std::fs::metadata(mypal_core::config::Config::path()).and_then(|m| m.modified()).ok();
    }
    match res {
        Ok(()) => ok(Ok(pal.cfg.clone())),
        Err(e) => {
            // Drop settings applied before the bad one: nothing was saved, so go back to the file.
            if let Ok(c) = mypal_core::config::Config::load() {
                pal.cfg = c;
            }
            bad(format!("{e:#}")) // a bad setting is the caller's mistake: 400, not 500
        }
    }
}

#[derive(Deserialize)]
struct Del {
    kind: String,
    id: Option<String>,
    from: Option<i64>,
    to: Option<i64>,
}

async fn delete(State(s): S, Json(b): Json<Del>) -> R {
    let pal = s.pal.read().await;
    let id = b.id.unwrap_or_default();
    ok(match b.kind.as_str() {
        "mistake" => pal.delete_mistake(&id).await.map(|n| json!({"deleted": n})),
        "pattern" => pal.delete_pattern(&id).await.map(|n| json!({"deleted": n})),
        "goal" => pal.delete_goal(&id).await.map(|n| json!({"deleted": n})),
        "range" => pal.delete_range(b.from.unwrap_or(0), b.to.unwrap_or(0)).await.map(|n| json!({"deleted": n})),
        "all" => pal.delete_all().await.map(|_| json!({"deleted": "all"})),
        k => return bad(format!("unknown delete kind {k}")),
    })
}

async fn export(State(s): S) -> R {
    ok(s.pal.read().await.export().await)
}

async fn import(State(s): S, Json(b): Json<Value>) -> R {
    ok(s.pal.read().await.import(&b).await.map(|n| json!({"imported": n})))
}
