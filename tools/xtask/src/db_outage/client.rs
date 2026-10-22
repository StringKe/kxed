use super::bounds;
use super::wire::post_json_for;
use crate::protocol::http::{request_for, Response};
use crate::rooms_cluster::client::series;
use crate::support::rate_limit::retry_rate_limited;
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::time::{Duration, Instant};

const NOW_START: &str = "kxed_task_start_total{mode=\"normal\",trigger=\"now\"}";

/// 一次请求的结局：`status` 为 `None` 表示没有拿到 HTTP 应答（连接失败、读超时或应答畸形）。
pub struct Probe {
    pub status: Option<u16>,
    pub elapsed: Duration,
    pub body: Value,
}

impl Probe {
    /// 数据源暂时不可用：上限内返回 503，客户端可以退避重试。
    pub fn unavailable(&self) -> bool {
        self.status == Some(503) && self.elapsed <= bounds::request()
    }

    /// hang 场景：handler 等满 `server.http.handler_timeout` 被取消，上限内返回 504。
    pub fn timed_out(&self) -> bool {
        self.status == Some(504)
            && self.elapsed <= bounds::request()
            && self.body["error"] != "task_commit_unknown"
    }

    /// 写入发出后才失去确认的提交：上限内返回 504，响应体带可查询的 TaskId。
    pub fn commit_unknown(&self) -> bool {
        self.status == Some(504)
            && self.elapsed <= bounds::request()
            && self.body["error"] == "task_commit_unknown"
            && self.body["task_id"]
                .as_str()
                .is_some_and(|id| !id.is_empty())
    }

    pub fn describe(&self) -> String {
        format!(
            "status={:?} elapsed={}ms body={}",
            self.status,
            self.elapsed.as_millis(),
            self.body
        )
    }
}

pub struct Client {
    authorization: String,
    cookie: Option<String>,
}

impl Client {
    pub fn new(operator: &str) -> Self {
        Self {
            authorization: format!("Bearer {operator}"),
            cookie: None,
        }
    }

    fn send(
        &self,
        port: u16,
        method: &str,
        path: &str,
        key: Option<&str>,
        body: Option<&[u8]>,
    ) -> (Result<Response>, Duration) {
        let mut headers = vec![("Authorization", self.authorization.as_str())];
        if let Some(cookie) = &self.cookie {
            headers.push(("Cookie", cookie.as_str()));
        }
        if let Some(key) = key {
            headers.push(("Idempotency-Key", key));
        }
        // 被限流后的重试不计入耗时，`elapsed` 只量最后一次请求。
        let mut started = Instant::now();
        let response = retry_rate_limited(|| {
            started = Instant::now();
            match body {
                Some(body) => post_json_for(port, path, &headers, body, bounds::client_timeout()),
                None => request_for(port, method, path, &headers, bounds::client_timeout()),
            }
        });
        (response, started.elapsed())
    }

    fn probe(&self, port: u16, method: &str, path: &str) -> (Probe, Option<Response>) {
        self.probe_keyed(port, method, path, None)
    }

    fn probe_keyed(
        &self,
        port: u16,
        method: &str,
        path: &str,
        key: Option<&str>,
    ) -> (Probe, Option<Response>) {
        self.probe_body(port, method, path, key, None)
    }

    fn probe_body(
        &self,
        port: u16,
        method: &str,
        path: &str,
        key: Option<&str>,
        body: Option<&[u8]>,
    ) -> (Probe, Option<Response>) {
        let (response, elapsed) = self.send(port, method, path, key, body);
        match response {
            Ok(response) => {
                let body = serde_json::from_slice(&response.body).unwrap_or_else(|_| {
                    Value::String(String::from_utf8_lossy(&response.body).into_owned())
                });
                let probe = Probe {
                    status: Some(response.status),
                    elapsed,
                    body,
                };
                (probe, Some(response))
            }
            Err(error) => {
                let probe = Probe {
                    status: None,
                    elapsed,
                    body: Value::String(format!("{error:#}")),
                };
                (probe, None)
            }
        }
    }

    /// 首次访问由服务端签发 session cookie，之后所有进程都带同一个 cookie。
    pub fn establish(&mut self, port: u16) -> Result<Probe> {
        let (probe, response) = self.probe(port, "GET", "/plugins");
        self.cookie = response
            .as_ref()
            .and_then(|response| response.set_cookies.first())
            .and_then(|cookie| cookie.split(';').next())
            .map(str::to_owned);
        ensure!(
            self.cookie.is_some(),
            "first /plugins issued no session cookie: {}",
            probe.describe()
        );
        Ok(probe)
    }

    pub fn plugins(&self, port: u16) -> Probe {
        self.probe(port, "GET", "/plugins").0
    }

    pub fn submit(&self, port: u16, millis: u64, key: &str) -> Probe {
        self.probe_keyed(port, "POST", &sleep_path(millis), Some(key))
            .0
    }

    /// 供 `idempotent::resubmit` 使用：没有拿到应答时状态为 `None`。
    pub fn post_keyed(&self, port: u16, path: &str, key: &str) -> (Option<u16>, Value) {
        let probe = self.probe_keyed(port, "POST", path, Some(key)).0;
        (probe.status, probe.body)
    }

    /// 发布带 key 的 audit Event；动作文本与 key 相同，账本按它查每个 durable 订阅者写了几行。
    pub fn emit_audit(&self, port: u16, key: &str) -> Probe {
        let body = serde_json::json!({ "text": key }).to_string();
        self.probe_body(port, "POST", "/audit", Some(key), Some(body.as_bytes()))
            .0
    }

    /// 给 `subject` 发一条在线推送通知，成功时应答体是通知 id。
    pub fn notify(&self, port: u16, subject: &str, text: &str) -> Probe {
        let body = serde_json::json!({ "text": text }).to_string();
        self.probe_body(
            port,
            "POST",
            &format!("/notify/{subject}"),
            None,
            Some(body.as_bytes()),
        )
        .0
    }

    pub fn get(&self, port: u16, path: &str) -> Probe {
        self.probe(port, "GET", path).0
    }

    pub fn post(&self, port: u16, path: &str) -> Probe {
        self.probe(port, "POST", path).0
    }

    pub fn lookup(&self, port: u16, id: &str) -> Option<u16> {
        self.probe(port, "GET", &format!("/tasks/{id}")).0.status
    }

    pub fn ready(&self, port: u16) -> Option<u16> {
        self.probe(port, "GET", "/readyz").0.status
    }

    /// `None` 表示这次读不到状态（存储尚未恢复或 owner 不可达），由调用方继续轮询。
    pub fn status(&self, port: u16, id: &str) -> Option<String> {
        let probe = self.probe(port, "GET", &format!("/tasks/{id}")).0;
        if probe.status != Some(200) {
            return None;
        }
        probe.body["status"].as_str().map(str::to_owned)
    }

    pub fn result(&self, port: u16, id: &str) -> Probe {
        self.probe(port, "GET", &format!("/tasks/{id}/result")).0
    }

    pub fn started(&self, port: u16) -> Result<f64> {
        series(&self.metrics(port)?, NOW_START)
    }

    pub fn metrics(&self, port: u16) -> Result<String> {
        let (probe, response) = self.probe(port, "GET", "/metrics");
        let response =
            response.with_context(|| format!("metrics on {port}: {}", probe.describe()))?;
        ensure!(
            response.status == 200,
            "metrics on {port} returned {}",
            response.status
        );
        Ok(String::from_utf8(response.body)?)
    }
}

pub fn sleep_path(millis: u64) -> String {
    format!("/tasks/sleep?ms={millis}")
}

pub fn host_secs() -> u64 {
    std::time::UNIX_EPOCH
        .elapsed()
        .map_or(0, |since| since.as_secs())
}

pub fn task_id(probe: &Probe) -> Result<String> {
    match (probe.status, probe.body["id"].as_str()) {
        (Some(200), Some(id)) => Ok(id.to_owned()),
        _ => bail!("task submission {}", probe.describe()),
    }
}

/// session 计数的账本。5xx 应答不保存 session，但写入已发出、应答却丢失时（hang 场景的命令超时）
/// 写入可能晚到生效，所以每次失败给下一次成功留一个跳号额度；回退或超出额度都是丢失或重复。
#[derive(Default)]
pub struct Visits {
    last: u64,
    unknown: u64,
    pub skipped: u64,
}

impl Visits {
    pub fn last(&self) -> u64 {
        self.last
    }

    /// 返回这次请求是否成功；成功时校验计数，失败时只累计跳号额度。
    pub fn record(&mut self, probe: &Probe, node: usize) -> Result<bool> {
        let value = match (probe.status, probe.body["visits"].as_u64()) {
            (Some(200), Some(value)) => value,
            _ => {
                self.unknown += 1;
                return Ok(false);
            }
        };
        ensure!(
            value > self.last && value <= self.last + 1 + self.unknown,
            "node {node} returned visits={value} after {} with {} unconfirmed writes",
            self.last,
            self.unknown
        );
        self.skipped += value - self.last - 1;
        self.last = value;
        self.unknown = 0;
        Ok(true)
    }
}
