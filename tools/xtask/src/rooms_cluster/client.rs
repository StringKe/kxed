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

    pub fn post_json_keyed(
        &self,
        port: u16,
        path: &str,
        key: &str,
        body: &[u8],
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
                "POST",
                path,
                &headers,
                Some(body),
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

    pub fn score(&self, port: u16, room: &str, points: u64) -> Result<Scored> {
        let body = format!(r#"{{"points":{points}}}"#);
        let response = self
            .request(
                port,
                "POST",
                &format!("/rooms/{room}/score"),
                Some(body.as_bytes()),
            )
            .ok();
        classify(
            response.as_ref().map(|response| response.status),
            response.as_ref().map_or(&[][..], |response| &response.body),
        )
        .with_context(|| format!("score {room} on {port}"))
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

#[derive(Debug, PartialEq, Eq)]
pub enum Scored {
    Accepted,
    Retry,
    Unknown,
}

/// `ResidentCallError::may_have_executed` 的框架结局；`resident_panic` 也在其中，
/// 房间 handler 的 panic 因此只记未知额，由 settle 的上限兜住重复入账。
const MAY_HAVE_EXECUTED: [&str; 4] = [
    "resident_interrupted",
    "resident_reply_undeliverable",
    "resident_timeout",
    "resident_panic",
];

/// 200 是收下；503 与连接失败（`status` 为 `None`）确定没进 handler，可重发；
/// 按响应体 `error` 里的 code 判定可能已执行的结局，其余一律失败。
pub fn classify(status: Option<u16>, body: &[u8]) -> Result<Scored> {
    match status {
        None | Some(503) => return Ok(Scored::Retry),
        Some(200) => return Ok(Scored::Accepted),
        Some(_) => {}
    }
    let code = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|value| value.get("error")?.as_str().map(str::to_owned));
    if code
        .as_deref()
        .is_some_and(|code| MAY_HAVE_EXECUTED.contains(&code))
    {
        return Ok(Scored::Unknown);
    }
    bail!(
        "returned {}: {}",
        status.unwrap_or_default(),
        String::from_utf8_lossy(body)
    )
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

#[cfg(test)]
mod tests {
    use super::{classify, Scored};

    #[test]
    fn score_outcomes_follow_the_resident_error_code() {
        assert_eq!(
            classify(Some(200), b"accepted\n").unwrap(),
            Scored::Accepted
        );
        assert_eq!(classify(None, b"").unwrap(), Scored::Retry);
        let busy = br#"{"error":"resident_busy","message":"x"}"#;
        assert_eq!(classify(Some(503), busy).unwrap(), Scored::Retry);
        for (status, code) in [
            (502, "resident_interrupted"),
            (502, "resident_reply_undeliverable"),
            (504, "resident_timeout"),
            (500, "resident_panic"),
        ] {
            let body = format!(r#"{{"error":"{code}","message":"resident call was interrupted"}}"#);
            assert_eq!(
                classify(Some(status), body.as_bytes()).unwrap(),
                Scored::Unknown,
                "{code}"
            );
        }
    }

    #[test]
    fn only_the_code_marks_an_outcome_unknown() {
        let message_only = br#"{"message":"resident_interrupted"}"#;
        assert!(classify(Some(502), message_only).is_err());
        assert!(classify(Some(502), b"bad gateway").is_err());
        let too_large = br#"{"error":"resident_too_large","message":"x"}"#;
        assert!(classify(Some(413), too_large).is_err());
        assert!(classify(Some(400), br#"{"error":"bad_request"}"#).is_err());
    }
}
