//! LLM client for any OpenAI-compatible API (F7-AC8): GaussMeridian, OpenAI, Gemini, Claude,
//! DeepSeek, OpenRouter, Ollama, vLLM or any custom gateway. Chat and embeddings are two endpoints
//! and may use different providers (F7-AC9). Meridian keeps its first-run bootstrap (account ->
//! org -> project -> API key) so the user never opens the Meridian console (F8-AC3).
use crate::{config::Config, secrets};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};

/// A provider myPal knows how to reach. `base` empty: the user must give a URL.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub base: &'static str,
    pub needs_key: bool,
    pub embeddings: bool,
}

const fn p(id: &'static str, name: &'static str, base: &'static str, needs_key: bool, embeddings: bool) -> Preset {
    Preset { id, name, base, needs_key, embeddings }
}

/// Every provider speaks the OpenAI wire format (`/chat/completions`, `/embeddings`, `/models`).
/// Claude through Anthropic's OpenAI-compatible endpoint, Gemini through `/v1beta/openai`.
pub const PRESETS: [Preset; 9] = [
    p("meridian", "GaussMeridian", "", true, true), // base from `meridian_url`
    p("openai", "OpenAI", "https://api.openai.com/v1", true, true),
    p("gemini", "Google Gemini", "https://generativelanguage.googleapis.com/v1beta/openai", true, true),
    p("anthropic", "Anthropic Claude", "https://api.anthropic.com/v1", true, false),
    p("deepseek", "DeepSeek", "https://api.deepseek.com/v1", true, false),
    p("openrouter", "OpenRouter", "https://openrouter.ai/api/v1", true, true),
    p("ollama", "Ollama", "http://127.0.0.1:11434/v1", false, true),
    p("vllm", "vLLM", "", false, true),
    p("custom", "Custom (OpenAI-compatible)", "", false, true),
];

pub fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// Keychain account of a provider's key: Meridian's is per endpoint (bundled and remote stacks
/// differ), every other provider has one key (`MYPAL_LLM_KEY` overrides them all).
pub fn key_account(provider: &str, meridian_url: &str) -> String {
    if provider == "meridian" {
        secrets::meridian_account(meridian_url)
    } else {
        format!("llm-key:{provider}")
    }
}

/// How long to wait before retry `attempt` (0-based) after an answer with `status`, or None to stop.
/// A rate limit (429, Gemini's free tier) gets one retry after 2 s. Every other status is final: a
/// busy provider (503) fails at once so the user sees the error and retries by hand, and each
/// retry is a billed request.
fn retry_delay(status: u16, attempt: u32) -> Option<std::time::Duration> {
    (attempt == 0 && status == 429).then(|| std::time::Duration::from_secs(2))
}

/// One provider endpoint: where to send, with which key and model.
#[derive(Clone, Debug)]
pub struct Endpoint {
    pub provider: String,
    /// Up to the API version, e.g. `https://api.openai.com/v1`; empty when the user gave none.
    pub base: String,
    pub key: Option<String>,
    pub model: String,
}

impl Endpoint {
    /// `url` empty means the preset's default base. The key comes from the Keychain.
    pub fn resolve(provider: &str, url: &str, model: &str, meridian_url: &str) -> Self {
        let meridian_url = meridian_url.trim_end_matches('/');
        let base = match (url.trim(), preset(provider)) {
            (u, _) if !u.is_empty() => u.to_string(),
            (_, Some(p)) if p.id == "meridian" => format!("{meridian_url}/v1"),
            (_, Some(p)) => p.base.to_string(),
            (_, None) => String::new(),
        };
        Self {
            provider: provider.into(),
            base: base.trim_end_matches('/').into(),
            key: secrets::get(&key_account(provider, meridian_url)),
            model: model.into(),
        }
    }

    fn name(&self) -> &str {
        preset(&self.provider).map(|p| p.name).unwrap_or(&self.provider)
    }

    /// Meridian takes `x-api-key`; Claude's native routes (`/models`) take `x-api-key` with a
    /// version header, its OpenAI-compatible ones a bearer token; everyone else a bearer token.
    fn auth(&self, req: reqwest::RequestBuilder) -> Result<reqwest::RequestBuilder> {
        if self.base.is_empty() {
            bail!("{} has no base URL: set it in Settings", self.name());
        }
        Ok(match (self.provider.as_str(), &self.key) {
            ("meridian", Some(k)) => req.header("x-api-key", k),
            ("meridian", None) => bail!("no Meridian API key: run `mypal init`"),
            ("anthropic", Some(k)) => req.bearer_auth(k).header("x-api-key", k).header("anthropic-version", "2023-06-01"),
            (_, Some(k)) => req.bearer_auth(k),
            (p, None) if preset(p).is_some_and(|p| p.needs_key) => bail!("no API key for {}: add it in Settings", self.name()),
            (_, None) => req,
        })
    }

    /// The model ids the provider offers (`GET /models`); Gemini prefixes them with `models/`.
    pub async fn models(&self) -> Result<Vec<String>> {
        let http = reqwest::Client::new();
        let res = self.auth(http.get(format!("{}/models", self.base)))?.timeout(std::time::Duration::from_secs(10)).send().await?;
        let status = res.status();
        let text = res.text().await?;
        if !status.is_success() {
            bail!("{} /models: HTTP {status}: {}", self.name(), &text[..text.len().min(200)]);
        }
        let v: Value = serde_json::from_str(&text).context("model list is not JSON")?;
        let mut ids: Vec<String> = v["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m["id"].as_str())
            .map(|id| id.trim_start_matches("models/").to_string())
            .collect();
        ids.sort();
        Ok(ids)
    }
}

pub struct Llm {
    pub chat: Endpoint,
    pub embed: Endpoint,
    meridian_url: String,
    http: reqwest::Client,
    /// Last check of the providers other than Meridian, and when: the menu bar polls every 5 s,
    /// and a paid API should not get a model-list call that often.
    checked: std::sync::Mutex<Option<(std::time::Instant, Result<(), String>)>>,
}

impl Llm {
    pub fn new(cfg: &Config) -> Self {
        Self {
            chat: Endpoint::resolve(&cfg.chat_provider, &cfg.chat_url, &cfg.chat_model, &cfg.meridian_url),
            embed: Endpoint::resolve(&cfg.embed_provider, &cfg.embed_url, &cfg.embed_model, &cfg.meridian_url),
            meridian_url: cfg.meridian_url.trim_end_matches('/').into(),
            http: reqwest::Client::new(),
            checked: Default::default(),
        }
    }

    /// Chat or embeddings goes through Meridian (its key is bootstrapped by `init`).
    pub fn uses_meridian(&self) -> bool {
        self.chat.provider == "meridian" || self.embed.provider == "meridian"
    }

    /// Every endpoint in use has the key its provider needs.
    pub fn has_key(&self) -> bool {
        [&self.chat, &self.embed].iter().all(|e| e.key.is_some() || !preset(&e.provider).is_some_and(|p| p.needs_key))
    }

    /// Store Meridian's key on every endpoint that uses it.
    pub fn set_meridian_key(&mut self, key: String) {
        for e in [&mut self.chat, &mut self.embed] {
            if e.provider == "meridian" {
                e.key = Some(key.clone());
            }
        }
    }

    /// Meridian answers `/health`; other providers are up when they list their models.
    pub async fn health(&self) -> Result<()> {
        if self.uses_meridian() {
            let s = self.http.get(format!("{}/health", self.meridian_url)).timeout(std::time::Duration::from_secs(10)).send().await?.status();
            if !s.is_success() {
                bail!("Meridian health: HTTP {s}");
            }
        }
        if let Some((at, res)) = self.checked.lock().unwrap().as_ref() {
            if at.elapsed() < std::time::Duration::from_secs(60) {
                return res.clone().map_err(anyhow::Error::msg);
            }
        }
        let mut res = Ok(());
        for e in [&self.chat, &self.embed] {
            if e.provider != "meridian" {
                if let Err(err) = e.models().await {
                    res = Err(format!("{err:#}"));
                    break;
                }
            }
        }
        *self.checked.lock().unwrap() = Some((std::time::Instant::now(), res.clone()));
        res.map_err(anyhow::Error::msg)
    }

    async fn post(&self, e: &Endpoint, path: &str, body: Value) -> Result<Value> {
        let req = e.auth(self.http.post(format!("{}{}", e.base, path)).json(&body))?;
        let mut attempt = 0;
        let res = loop {
            let res = req.try_clone().context("request cannot be resent")?.timeout(std::time::Duration::from_secs(120)).send().await?;
            if std::env::var("MYPAL_DEBUG").is_ok() {
                eprintln!("llm {path} attempt {attempt} -> {}", res.status());
            }
            match retry_delay(res.status().as_u16(), attempt) {
                Some(wait) => {
                    tokio::time::sleep(wait).await;
                    attempt += 1;
                }
                None => break res,
            }
        };
        let status = res.status();
        let text = res.text().await?;
        if !status.is_success() {
            bail!("{} {path}: HTTP {status}: {}", e.name(), &text[..text.len().min(300)]);
        }
        serde_json::from_str(&text).with_context(|| format!("{} returned non-JSON", e.name()))
    }

    /// One chat turn; returns the assistant text.
    pub async fn chat(&self, system: &str, user: &str, temperature: f32) -> Result<String> {
        let body = json!({
            "model": self.chat.model,
            "temperature": temperature,
            "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}],
        });
        let v = self.post(&self.chat, "/chat/completions", body).await?;
        v["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_string)
            .context("chat reply has no content")
    }

    pub async fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let v = self.post(&self.embed, "/embeddings", json!({"model": self.embed.model, "input": text})).await?;
        serde_json::from_value(v["data"][0]["embedding"].clone()).context("embedding missing")
    }

    /// Create a local Meridian account, org, project and project key. Returns the key.
    pub async fn bootstrap(&self) -> Result<String> {
        let id = crate::new_id();
        let email = format!("mypal-{id}@mypal.local");
        let password = format!("Mp-{}-{}-A1!", crate::new_id(), crate::new_id());
        let user = json!({"email": email, "username": format!("mypal{id}"), "password": password});
        let reg = self.post_open("/v1/auth/register", user, None).await?;
        let token = match reg["token"].as_str() {
            Some(t) => t.to_string(),
            None => self.post_open("/v1/auth/login", json!({"email": email, "password": password}), None).await?["token"]
                .as_str()
                .context("login returned no token")?
                .to_string(),
        };
        let org = self.post_open("/v1/orgs", json!({"name": "mypal"}), Some(&token)).await?;
        let org = org["id"].as_str().context("org id")?;
        let proj = self.post_open(&format!("/v1/orgs/{org}/projects"), json!({"name": "mypal"}), Some(&token)).await?;
        let proj = proj["id"].as_str().context("project id")?;
        let key = self.post_open("/v1/api/keys", json!({"name": "mypal", "project_id": proj}), Some(&token)).await?;
        let key = key["api_key"].as_str().context("api key")?.to_string();
        // New projects start with a zero budget, which blocks every call.
        let res = self
            .http
            .patch(format!("{}/v1/project/settings", self.meridian_url))
            .header("x-api-key", &key)
            .json(&json!({"budget_monthly": 5}))
            .send()
            .await?;
        if !res.status().is_success() {
            bail!("Meridian project budget: HTTP {}", res.status());
        }
        Ok(key)
    }

    /// A Meridian console call (no project key yet): optional bearer token, one attempt.
    async fn post_open(&self, path: &str, body: Value, bearer: Option<&str>) -> Result<Value> {
        let mut req = self.http.post(format!("{}{}", self.meridian_url, path)).json(&body);
        if let Some(t) = bearer {
            req = req.bearer_auth(t);
        }
        let res = req.send().await?;
        let status = res.status();
        let text = res.text().await?;
        if !status.is_success() {
            bail!("Meridian {path}: HTTP {status}: {}", &text[..text.len().min(300)]);
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn retries_a_rate_limit_once() {
        assert_eq!(retry_delay(429, 0), Some(Duration::from_secs(2)));
        assert_eq!(retry_delay(429, 1), None);
        for status in [500, 502, 503, 504, 200, 400, 401, 404, 422] {
            assert_eq!(retry_delay(status, 0), None, "{status} fails fast or succeeds");
        }
    }

    /// A server on a free port that answers every request with `status` and counts them.
    fn mock_provider(status: u16) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        use std::sync::{atomic::{AtomicUsize, Ordering}, Arc};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        std::thread::spawn(move || {
            for mut c in listener.incoming().flatten() {
                let mut buf = vec![0u8; 16384];
                let mut n = 0;
                // Headers, then the body Content-Length announces.
                loop {
                    n += c.read(&mut buf[n..]).unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).to_string();
                    if let Some(i) = head.find("\r\n\r\n") {
                        let len = head.to_lowercase().split("content-length: ").nth(1).and_then(|r| r.split("\r\n").next()).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
                        if n >= i + 4 + len {
                            break;
                        }
                    } else if n == 0 {
                        break;
                    }
                }
                seen.fetch_add(1, Ordering::SeqCst);
                let body = r#"{"error":"mock"}"#;
                let _ = write!(c, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        (base, count)
    }

    async fn requests_for(status: u16) -> (bool, usize) {
        let (base, count) = mock_provider(status);
        let mut llm = Llm::new(&Config::default());
        llm.chat = Endpoint { provider: "custom".into(), base, key: None, model: "m".into() };
        let failed = llm.chat("s", "u", 0.0).await.is_err();
        (failed, count.load(std::sync::atomic::Ordering::SeqCst))
    }

    #[tokio::test]
    async fn a_503_costs_one_request() {
        assert_eq!(requests_for(503).await, (true, 1));
    }

    #[tokio::test]
    async fn a_429_costs_two_requests() {
        assert_eq!(requests_for(429).await, (true, 2));
    }

    #[test]
    fn resolves_bases() {
        let r = |p, u| Endpoint::resolve(p, u, "m", "http://127.0.0.1:8000/").base;
        assert_eq!(r("meridian", ""), "http://127.0.0.1:8000/v1");
        assert_eq!(r("openai", ""), "https://api.openai.com/v1");
        assert_eq!(r("gemini", ""), "https://generativelanguage.googleapis.com/v1beta/openai");
        assert_eq!(r("ollama", "http://10.0.0.2:11434/v1/"), "http://10.0.0.2:11434/v1");
        assert_eq!(r("custom", ""), "");
        assert_eq!(r("nope", ""), "");
        assert_eq!(key_account("meridian", "http://h:8000"), "meridian-key:http://h:8000");
        assert_eq!(key_account("openai", "http://h:8000"), "llm-key:openai");
    }

    #[test]
    fn auth_per_provider() {
        let http = reqwest::Client::new();
        let e = |provider: &str, base: &str, key: Option<&str>| Endpoint { provider: provider.into(), base: base.into(), key: key.map(Into::into), model: "m".into() };
        let headers = |e: Endpoint| e.auth(http.get("http://x/")).map(|r| r.build().unwrap().headers().clone());
        let h = headers(e("meridian", "http://x/v1", Some("k"))).unwrap();
        assert_eq!(h["x-api-key"], "k");
        assert!(h.get("authorization").is_none());
        let h = headers(e("openai", "http://x/v1", Some("k"))).unwrap();
        assert_eq!(h["authorization"], "Bearer k");
        let h = headers(e("anthropic", "http://x/v1", Some("k"))).unwrap();
        assert_eq!((h["authorization"].to_str().unwrap(), h["x-api-key"].to_str().unwrap()), ("Bearer k", "k"));
        assert!(headers(e("ollama", "http://x/v1", None)).unwrap().get("authorization").is_none());
        assert!(headers(e("openai", "http://x/v1", None)).unwrap_err().to_string().contains("no API key for OpenAI"));
        assert!(headers(e("custom", "", None)).unwrap_err().to_string().contains("no base URL"));
    }
}
