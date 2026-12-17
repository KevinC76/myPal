//! Minimal ChironDB HTTP client: SQL, vector collections, BM25+vector text search.
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

pub struct Chiron {
    base: String,
    http: reqwest::Client,
}

/// A SQL parameter.
pub enum P {
    I(i64),
    F(f64),
    T(String),
}

impl From<&str> for P {
    fn from(s: &str) -> Self {
        P::T(s.into())
    }
}
impl From<String> for P {
    fn from(s: String) -> Self {
        P::T(s)
    }
}
impl From<i64> for P {
    fn from(v: i64) -> Self {
        P::I(v)
    }
}

fn param(p: &P) -> Value {
    match p {
        P::I(v) => json!({"type": "integer", "value": v}),
        P::F(v) => json!({"type": "float", "value": v}),
        P::T(v) => json!({"type": "text", "value": v}),
    }
}

/// A row as column -> plain JSON value.
pub type Row = Map<String, Value>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hit {
    pub id: String,
    pub score: f32,
    #[serde(default)]
    pub payload: Value,
}

impl Chiron {
    pub fn new(base: &str) -> Self {
        Self { base: base.trim_end_matches('/').into(), http: reqwest::Client::new() }
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value> {
        let mut req = self.http.request(method, format!("{}{}", self.base, path));
        if let Some(b) = body {
            req = req.json(&b);
        }
        let res = req.timeout(std::time::Duration::from_secs(30)).send().await?;
        let status = res.status();
        let text = res.text().await?;
        if !status.is_success() {
            bail!("ChironDB {path}: HTTP {status}: {}", &text[..text.len().min(300)]);
        }
        Ok(if text.is_empty() { Value::Null } else { serde_json::from_str(&text)? })
    }

    pub async fn health(&self) -> Result<String> {
        let v = self.call(reqwest::Method::GET, "/health", None).await?;
        Ok(v["version"].as_str().unwrap_or("?").to_string())
    }

    /// Run statements in one transaction; returns each statement's rows (empty for mutations).
    pub async fn batch(&self, stmts: &[(&str, Vec<P>)]) -> Result<Vec<Vec<Row>>> {
        let statements: Vec<Value> = stmts
            .iter()
            .map(|(sql, ps)| json!({"sql": sql, "parameters": ps.iter().map(param).collect::<Vec<_>>()}))
            .collect();
        let v = self.call(reqwest::Method::POST, "/v1/sql", Some(json!({"statements": statements}))).await?;
        if v["committed"] == false {
            bail!("ChironDB transaction not committed: {v}");
        }
        let results = v["results"].as_array().cloned().unwrap_or_default();
        Ok(results
            .iter()
            .map(|r| {
                let cols: Vec<String> = r["columns"]
                    .as_array()
                    .map(|c| c.iter().map(|c| c.as_str().unwrap_or("").to_string()).collect())
                    .unwrap_or_default();
                r["rows"]
                    .as_array()
                    .map(|rows| {
                        rows.iter()
                            .map(|row| {
                                cols.iter()
                                    .zip(row.as_array().into_iter().flatten())
                                    .map(|(c, cell)| (c.clone(), cell["value"].clone()))
                                    .collect()
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect())
    }

    pub async fn query(&self, sql: &str, ps: Vec<P>) -> Result<Vec<Row>> {
        Ok(self.batch(&[(sql, ps)]).await?.pop().unwrap_or_default())
    }

    pub async fn exec(&self, sql: &str, ps: Vec<P>) -> Result<()> {
        self.batch(&[(sql, ps)]).await.map(|_| ())
    }

    /// Is there a row with this id? `table` is always one of ours, never input.
    pub async fn exists(&self, table: &str, id: &str) -> Result<bool> {
        Ok(!self.query(&format!("SELECT id FROM {table} WHERE id = $1"), vec![id.into()]).await?.is_empty())
    }

    /// Create a collection (no-op if it exists): dense vectors of `dim`, plus a BM25 index when `text` is set.
    pub async fn create_collection(&self, name: &str, dim: usize, text: bool) -> Result<()> {
        let mut body = json!({"name": name, "vector_dim": dim, "metric": "cosine", "shards": 1, "replicas": 1});
        if text {
            body["text_analyzer"] = "standard".into();
        }
        match self.call(reqwest::Method::POST, "/v1/collections", Some(body)).await {
            Err(e) if e.to_string().contains("already_exists") => Ok(()),
            r => r.map(|_| ()),
        }
    }

    /// Every collection's vector size by name (`GET /v1/collections`).
    pub async fn collection_dims(&self) -> Result<HashMap<String, usize>> {
        let v = self.call(reqwest::Method::GET, "/v1/collections", None).await?;
        Ok(v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| Some((c["name"].as_str()?.to_string(), c["vector_dim"].as_u64()? as usize)))
            .collect())
    }

    pub async fn drop_collection(&self, name: &str) -> Result<()> {
        self.call(reqwest::Method::DELETE, &format!("/v1/collections/{name}"), None).await.map(|_| ())
    }

    pub async fn upsert(&self, col: &str, id: &str, vector: &[f32], payload: Value) -> Result<()> {
        let body = json!({"points": [{"id": id, "vector": vector, "payload": payload}], "wait": true});
        self.call(reqwest::Method::PUT, &format!("/v1/collections/{col}/points"), Some(body)).await.map(|_| ())
    }

    fn hits(v: Value) -> Result<Vec<Hit>> {
        Ok(serde_json::from_value(v["hits"].clone()).unwrap_or_default())
    }

    pub async fn search(&self, col: &str, vector: &[f32], k: usize, filter: Value) -> Result<Vec<Hit>> {
        let mut body = json!({"vector": vector, "k": k, "with_payload": true});
        if !filter.is_null() {
            body["filter"] = filter;
        }
        Self::hits(self.call(reqwest::Method::POST, &format!("/v1/collections/{col}/search"), Some(body)).await?)
    }

    /// Hybrid BM25 + dense search over payload field `text`.
    pub async fn text_search(&self, col: &str, query: &str, vector: &[f32], k: usize, filter: Value) -> Result<Vec<Hit>> {
        let mut body = json!({"query": query, "text_field": "text", "vector": vector, "k": k, "budget_ms": 2000});
        if !filter.is_null() {
            body["filter"] = filter;
        }
        Self::hits(
            self.call(reqwest::Method::POST, &format!("/v1/collections/{col}/text_hybrid_search"), Some(body)).await?,
        )
    }

    pub async fn delete_where(&self, col: &str, filter: Value) -> Result<u64> {
        let v = self
            .call(reqwest::Method::POST, &format!("/v1/collections/{col}/points/delete/filter"), Some(json!({"filter": filter})))
            .await?;
        Ok(v["deleted"].as_u64().unwrap_or(0))
    }
}

/// Typed getters for rows.
pub trait RowExt {
    fn s(&self, k: &str) -> String;
    fn i(&self, k: &str) -> i64;
}

impl RowExt for Row {
    fn s(&self, k: &str) -> String {
        self.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
    }
    fn i(&self, k: &str) -> i64 {
        self.get(k).and_then(|v| v.as_i64()).unwrap_or(0)
    }
}
