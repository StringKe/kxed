use crate::protocol::http::{self, Response};
use crate::support::{
    jwt::Signer,
    ports::Ports,
    process::{ensure_running, ChildGuard},
};
use crate::task_cluster_smoke::spawn::random_session_key;
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// admission 期限远大于断言的 ENOSPC 应答上限，写入阻塞造成的超时不会被误判为立即报错。
pub const ADMISSION: Duration = Duration::from_secs(5);
/// 阻塞形态的提交要等满 admission 期限才应答，客户端读期限放到 handler 期限（缺省 10s）之上。
const CLIENT_TIMEOUT: Duration = Duration::from_secs(15);

pub fn sleep_path(millis: u64) -> String {
    format!("/tasks/sleep?ms={millis}")
}

pub struct Node {
    pub process: ChildGuard,
    pub log: PathBuf,
    port: u16,
    token: String,
}

impl Node {
    pub fn spawn(binary: &Path, log_dir: &Path, storage_url: &str) -> Result<Self> {
        ensure!(
            binary.is_file(),
            "missing full-backend binary: {}",
            binary.display()
        );
        let (signer, key) = Signer::random()?;
        let token = signer.operator()?;
        let mut ports = Ports::new()?;
        let http = ports.tcp()?;
        let tcp = ports.tcp()?;
        let cluster = ports.tcp()?;
        let udp = ports.udp()?;
        let gossip = ports.udp()?;
        drop(ports);
        let log = log_dir.join("node.log");
        let stdout = File::create(&log)?;
        let stderr = stdout.try_clone()?;
        let process = Command::new(binary)
            .current_dir(log_dir)
            .env_clear()
            .env("KXED__AUTH__JWT__SECRET", key)
            .env(
                "KXED__SESSION__COOKIE__PROTECTION__KEY",
                random_session_key()?,
            )
            .env("KXED__SERVER__HTTP__BIND", format!("127.0.0.1:{http}"))
            .env("KXED__SERVER__TCP__BIND", format!("127.0.0.1:{tcp}"))
            .env("KXED__SERVER__UDP__BIND", format!("127.0.0.1:{udp}"))
            .env(
                "KXED__FABRIC__CLUSTER__BIND",
                format!("127.0.0.1:{cluster}"),
            )
            .env("KXED__FABRIC__GOSSIP__BIND", format!("127.0.0.1:{gossip}"))
            .env("KXED__TASKS__STORAGE__URL", storage_url)
            .env("KXED__TASKS__STORAGE__LEASE_DURATION", "3s")
            .env("KXED__TASKS__STORAGE__POLL_INTERVAL", "50ms")
            .env(
                "KXED__TASKS__ADMISSION_TIMEOUT",
                format!("{}s", ADMISSION.as_secs()),
            )
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr))
            .spawn()
            .map(ChildGuard::new)
            .with_context(|| format!("could not launch {}", binary.display()))?;
        Ok(Self {
            process,
            log,
            port: http,
            token,
        })
    }

    pub fn ensure_running(&mut self) -> Result<()> {
        ensure_running(&mut self.process, "full-backend")
    }

    pub fn request(&self, method: &str, path: &str) -> Result<Response> {
        self.request_with(method, path, None)
    }

    fn request_with(&self, method: &str, path: &str, key: Option<&str>) -> Result<Response> {
        let authorization = format!("Bearer {}", self.token);
        let mut headers = vec![("Authorization", authorization.as_str())];
        if let Some(key) = key {
            headers.push(("Idempotency-Key", key));
        }
        crate::support::rate_limit::retry_rate_limited(|| {
            http::request_for(self.port, method, path, &headers, CLIENT_TIMEOUT)
        })
    }

    /// 供 `idempotent::resubmit` 使用：没有拿到应答时状态为 `None`。
    pub fn post_keyed(&self, path: &str, key: &str) -> (Option<u16>, Value) {
        match self.request_with("POST", path, Some(key)) {
            Ok(response) => (
                Some(response.status),
                serde_json::from_slice(&response.body).unwrap_or(Value::Null),
            ),
            Err(_) => (None, Value::Null),
        }
    }

    /// `GET /tasks/{id}` 的状态码，没有拿到应答时为 `None`。
    pub fn lookup(&self, id: &str) -> Option<u16> {
        self.request("GET", &format!("/tasks/{id}"))
            .ok()
            .map(|response| response.status)
    }

    pub fn wait_ready(&self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if self
                .request("GET", "/readyz")
                .is_ok_and(|reply| reply.status == 200)
            {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        bail!("/readyz did not return 200 within 30s")
    }

    pub fn require_probe(&self, path: &str) -> Result<()> {
        let status = self.request("GET", path)?.status;
        ensure!(
            status == 200,
            "{path} returned {status} while the disk was full"
        );
        Ok(())
    }

    /// 返回状态码与耗时；应答体不是 JSON 时为 `Value::Null`。
    pub fn submit(&self, millis: u64, key: &str) -> Result<(u16, Duration, Value)> {
        let started = Instant::now();
        let response = self.request_with("POST", &sleep_path(millis), Some(key))?;
        let elapsed = started.elapsed();
        Ok((
            response.status,
            elapsed,
            serde_json::from_slice(&response.body).unwrap_or(Value::Null),
        ))
    }

    /// 与 `KxedTaskStorageFailing` 同口径：后台存储错误加上因存储失败被拒绝的提交。
    pub fn storage_failures(&self) -> Result<f64> {
        let response = self.request("GET", "/metrics")?;
        ensure!(
            response.status == 200,
            "metrics returned {}",
            response.status
        );
        let text = std::str::from_utf8(&response.body).context("metrics body was not UTF-8")?;
        let mut total = 0.0;
        for line in text.lines() {
            let storage_reject =
                line.starts_with("kxed_task_reject_total{") && line.contains("reason=\"storage\"");
            if let Some(rest) = line
                .strip_prefix("kxed_task_storage_error_total{")
                .or(storage_reject.then_some(line))
            {
                let value = rest.rsplit(' ').next().unwrap_or_default();
                total += value
                    .parse::<f64>()
                    .context("unparsable storage error counter")?;
            }
        }
        Ok(total)
    }

    /// 等 Task 到 succeeded 且结果等于提交的毫秒数。
    pub fn wait_succeeded(&self, id: &str, millis: u64, within: Duration) -> Result<()> {
        let deadline = Instant::now() + within;
        loop {
            let response = self.request("GET", &format!("/tasks/{id}/result"))?;
            if response.status == 200 {
                let body: Value = serde_json::from_slice(&response.body)?;
                ensure!(
                    body["outcome"] == "succeeded",
                    "task {id} outcome was {body}"
                );
                ensure!(body["value"] == millis, "task {id} value was {body}");
                return Ok(());
            }
            ensure!(
                response.status == 503 && Instant::now() < deadline,
                "task {id} result returned {} within {within:?}",
                response.status
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}
