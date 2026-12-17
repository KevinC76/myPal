//! GaussMeridian client: chat, embeddings, and the first-run bootstrap (account -> org ->
//! project -> API key) so the user never opens the Meridian console (F8-AC3).
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

/// How long to wait before retry `attempt` (0-based) after an answer with `status`, or None to stop.
/// A provider hiccup shows as a 5xx from Meridian (503 from the router when the provider is busy,
/// 500 from embeddings), a rate limit as 429 (Gemini's free tier): up to 3 retries, 1 s, 2 s, 4 s.
/// Any other status is final.
fn retry_delay(status: u16, attempt: u32) -> Option<std::time::Duration> {
    (attempt < 3 && (status == 429 || (500..600).contains(&status))).then(|| std::time::Duration::from_secs(1 << attempt))
}

pub struct Meridian {
    base: String,
    key: Option<String>,
    chat_model: String,
    embed_model: String,
    http: reqwest::Client,
}

impl Meridian {
    pub fn new(base: &str, key: Option<String>, chat_model: &str, embed_model: &str) -> Self {
        Self {
            base: base.trim_end_matches('/').into(),
            key,
            chat_model: chat_model.into(),
            embed_model: embed_model.into(),
            http: reqwest::Client::new(),
        }
    }

    pub fn has_key(&self) -> bool {
        self.key.is_some()
    }

    pub fn set_key(&mut self, key: String) {
        self.key = Some(key);
    }

    pub async fn health(&self) -> Result<()> {
        let s = self.http.get(format!("{}/health", self.base)).send().await?.status();
        if !s.is_success() {
            bail!("Meridian health: HTTP {s}");
        }
        Ok(())
    }

    async fn post(&self, path: &str, body: Value, bearer: Option<&str>) -> Result<Value> {
        let mut req = self.http.post(format!("{}{}", self.base, path)).json(&body);
        req = match (bearer, &self.key) {
            (Some(t), _) => req.bearer_auth(t),
            (None, Some(k)) => req.header("x-api-key", k),
            (None, None) => bail!("no Meridian API key: run `mypal init`"),
        };
        let mut attempt = 0;
        let res = loop {
            let res = req.try_clone().context("Meridian request cannot be resent")?.timeout(std::time::Duration::from_secs(120)).send().await?;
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
            bail!("Meridian {path}: HTTP {status}: {}", &text[..text.len().min(300)]);
        }
        serde_json::from_str(&text).context("Meridian returned non-JSON")
    }

    /// One chat turn; returns the assistant text.
    pub async fn chat(&self, system: &str, user: &str, temperature: f32) -> Result<String> {
        let body = json!({
            "model": self.chat_model,
            "temperature": temperature,
            "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}],
        });
        let v = self.post("/v1/chat/completions", body, None).await?;
        v["choices"][0]["message"]["content"]
            .as_str()
            .map(str::to_string)
            .context("chat reply has no content")
    }

    pub async fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let v = self.post("/v1/embeddings", json!({"model": self.embed_model, "input": text}), None).await?;
        serde_json::from_value(v["data"][0]["embedding"].clone()).context("embedding missing")
    }

    /// Create a local Meridian account, org, project and project key. Returns the key.
    pub async fn bootstrap(&self) -> Result<String> {
        let id = crate::new_id();
        let email = format!("mypal-{id}@mypal.local");
        let password = format!("Mp-{}-{}-A1!", crate::new_id(), crate::new_id());
        let user = json!({"email": email, "username": format!("mypal{id}"), "password": password});
        let reg = self.post_open("/v1/auth/register", user).await?;
        let token = match reg["token"].as_str() {
            Some(t) => t.to_string(),
            None => self.post_open("/v1/auth/login", json!({"email": email, "password": password})).await?["token"]
                .as_str()
                .context("login returned no token")?
                .to_string(),
        };
        let org = self.post("/v1/orgs", json!({"name": "mypal"}), Some(&token)).await?;
        let org = org["id"].as_str().context("org id")?;
        let proj = self.post(&format!("/v1/orgs/{org}/projects"), json!({"name": "mypal"}), Some(&token)).await?;
        let proj = proj["id"].as_str().context("project id")?;
        let key = self.post("/v1/api/keys", json!({"name": "mypal", "project_id": proj}), Some(&token)).await?;
        let key = key["api_key"].as_str().context("api key")?.to_string();
        // New projects start with a zero budget, which blocks every call.
        let res = self
            .http
            .patch(format!("{}/v1/project/settings", self.base))
            .header("x-api-key", &key)
            .json(&json!({"budget_monthly": 5}))
            .send()
            .await?;
        if !res.status().is_success() {
            bail!("Meridian project budget: HTTP {}", res.status());
        }
        Ok(key)
    }

    async fn post_open(&self, path: &str, body: Value) -> Result<Value> {
        let res = self.http.post(format!("{}{}", self.base, path)).json(&body).send().await?;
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
    use super::retry_delay;
    use std::time::Duration;

    #[test]
    fn retries_busy_and_failing_providers_with_backoff() {
        for status in [429, 500, 503] {
            let waits: Vec<_> = (0..4).map(|a| retry_delay(status, a)).collect();
            assert_eq!(waits, [Some(Duration::from_secs(1)), Some(Duration::from_secs(2)), Some(Duration::from_secs(4)), None], "{status}");
        }
        for status in [200, 400, 401, 404, 422] {
            assert_eq!(retry_delay(status, 0), None, "{status} fails fast or succeeds");
        }
    }
}
