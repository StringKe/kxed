use crate::protocol::http;
use crate::support::rate_limit::retry_rate_limited;
use anyhow::{bail, Context, Result};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub round: u64,
    pub pending: u64,
    pub settled: u64,
    pub fence: u64,
}

#[derive(Clone)]
pub struct Client {
    authorization: String,
}

impl Client {
    pub fn new(operator: &str) -> Self {
        Self {
            authorization: format!("Bearer {operator}"),
        }
    }

    pub fn request(
        &self,
        port: u16,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
    ) -> Result<http::Response> {
        let headers = [("Authorization", self.authorization.as_str())];
        retry_rate_limited(|| {
            http::request_with_headers_to(
                "127.0.0.1",
                port,
                "127.0.0.1",
                method,
                path,
                &headers,
                body,
            )
        })
    }

    pub fn request_keyed(
        &self,
        port: u16,
        method: &str,
        path: &str,
        key: &str,
    ) -> Result<http::Response> {
        let headers = [
            ("Authorization", self.authorization.as_str()),
            ("Idempotency-Key", key),
        ];
        retry_rate_limited(|| {
            http::request_with_headers_to(
                "127.0.0.1",
                port,
                "127.0.0.1",
                method,
                path,
                &headers,
                None,
            )
        })
    }

    /// 供 `idempotent::resubmit` 使用：没有拿到应答时状态为 `None`。
    pub fn post_keyed(&self, port: u16, path: &str, key: &str) -> (Option<u16>, Value) {
        match self.request_keyed(port, "POST", path, key) {
            Ok(response) => (
                Some(response.status),
                serde_json::from_slice(&response.body).unwrap_or(Value::Null),
            ),
            Err(_) => (None, Value::Null),
        }
    }

    pub fn lookup(&self, port: u16, id: &str) -> Option<u16> {
        self.request(port, "GET", &format!("/tasks/{id}"), None)
            .ok()
            .map(|response| response.status)
    }

    /// `Ok(true)` 表示房间确认收下这次计分；503 与连接失败是「没有可用 owner」，由调用方重试。
    pub fn score(&self, port: u16, room: &str, points: u64) -> Result<bool> {
        let body = format!(r#"{{"points":{points}}}"#);
        match self.request(
            port,
            "POST",
            &format!("/rooms/{room}/score"),
            Some(body.as_bytes()),
        ) {
            Ok(response) if response.status == 200 => Ok(true),
            Ok(response) if response.status == 503 => Ok(false),
            Ok(response) => bail!(
                "score {room} on {port} returned {}: {}",
                response.status,
                String::from_utf8_lossy(&response.body)
            ),
            Err(_) => Ok(false),
        }
    }

    pub fn snapshot(&self, port: u16, room: &str) -> Result<Option<Snapshot>> {
        let response = match self.request(port, "GET", &format!("/rooms/{room}"), None) {
            Ok(response) => response,
            Err(_) => return Ok(None),
        };
        if response.status == 503 {
            return Ok(None);
        }
        let text = String::from_utf8(response.body).context("snapshot is not UTF-8")?;
        if response.status != 200 {
            bail!(
                "snapshot {room} on {port} returned {}: {text}",
                response.status
            );
        }
        let field = |name: &str| -> Result<u64> {
            text.split_whitespace()
                .find_map(|part| part.strip_prefix(&format!("{name}=")))
                .with_context(|| format!("snapshot has no {name}: {text}"))?
                .parse()
                .with_context(|| format!("snapshot {name} is not a number: {text}"))
        };
        Ok(Some(Snapshot {
            round: field("round")?,
            pending: field("pending")?,
            settled: field("settled")?,
            fence: field("fence")?,
        }))
    }

    pub fn metrics(&self, port: u16) -> Result<String> {
        let response = self.request(port, "GET", "/metrics", None)?;
        if response.status != 200 {
            bail!("metrics on {port} returned {}", response.status);
        }
        Ok(String::from_utf8(response.body)?)
    }

    pub fn ready(&self, port: u16) -> bool {
        self.request(port, "GET", "/readyz", None)
            .is_ok_and(|response| response.status == 200)
    }
}

pub fn series(text: &str, name: &str) -> Result<f64> {
    let prefix = format!("{name} ");
    text.lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .with_context(|| format!("metric {name} is absent"))?
        .trim()
        .parse()
        .with_context(|| format!("metric {name} is not a number"))
}
