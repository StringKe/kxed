use super::Runtime;
use crate::Reject;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub(crate) const CONNECTION_CAPACITY: usize = 4_096;
pub(crate) const HTTP_OPERATIONS_CAPACITY: usize = 64;

/// `/healthz` 与 `/readyz` 是编排系统判活的唯一入口，而 `/metrics` 的 permit 挂在响应体上，
/// 慢读客户端可以长期占住它。给探针留一段不可被 scrape 抢占的余量，两类 operations 请求才不会互相饿死。
pub(crate) const HTTP_PROBE_RESERVED_SLOTS: usize = 16;
/// scrape 另占一个独立信号量：先查余量再取 permit 的两步在并发下会侵蚀探针余量。
pub(crate) const HTTP_SCRAPE_CAPACITY: usize = HTTP_OPERATIONS_CAPACITY - HTTP_PROBE_RESERVED_SLOTS;

#[derive(Clone, Copy)]
pub(crate) enum ConnectionProtocol {
    WebSocket,
    Tcp,
}

impl ConnectionProtocol {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::WebSocket => "websocket",
            Self::Tcp => "tcp",
        }
    }
}

pub(crate) struct ConnectionAdmission {
    _permit: tokio::sync::OwnedSemaphorePermit,
}

pub(crate) struct HttpRequestAdmission {
    _permit: tokio::sync::OwnedSemaphorePermit,
    _scrape: Option<tokio::sync::OwnedSemaphorePermit>,
}

#[derive(Clone, Copy)]
pub(crate) enum HttpListener {
    /// 公网与独立 WebSocket 端口，请求容量是 `server.http.max_in_flight`。
    Business,
    /// 独立 management 端口，请求容量是 operations semaphore。
    Operations,
}

/// 每个请求头（含 keep-alive 连接等待下一个请求的空闲期）必须在这段时间内读完。
pub(crate) const HTTP_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// 单个 HTTP listener 的连接边界。request permit 在请求头解析完才取，慢速发送请求头或
/// 空闲 keep-alive 的连接此前已经占住 fd、task 与读缓冲，只能按连接计数与读头时限约束。
#[derive(Clone)]
pub(crate) struct HttpConnectionLimit {
    slots: Arc<Semaphore>,
    busy: Arc<AtomicU64>,
    header_read_timeout: Duration,
}

impl HttpConnectionLimit {
    pub(crate) fn new(
        capacity: usize,
        busy: Arc<AtomicU64>,
        header_read_timeout: Duration,
    ) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(capacity)),
            busy,
            header_read_timeout,
        }
    }

    pub(crate) fn try_admit(&self) -> Option<OwnedSemaphorePermit> {
        let permit = self.slots.clone().try_acquire_owned().ok();
        if permit.is_none() {
            self.busy.fetch_add(1, Ordering::Relaxed);
        }
        permit
    }

    pub(crate) fn header_read_timeout(&self) -> Duration {
        self.header_read_timeout
    }
}

#[derive(Default)]
pub(super) struct HttpRequestAdmissionRejects {
    busy: std::sync::atomic::AtomicU64,
    closed: std::sync::atomic::AtomicU64,
}

impl HttpRequestAdmissionRejects {
    fn record(&self, reject: Reject) {
        let counter = match reject {
            Reject::Busy => &self.busy,
            _ => &self.closed,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn render(&self, output: &mut String, name: &str) {
        let _ = writeln!(output, "# TYPE {name} counter");
        for (reason, value) in [
            ("busy", self.busy.load(Ordering::Relaxed)),
            ("closed", self.closed.load(Ordering::Relaxed)),
        ] {
            let _ = writeln!(output, "{name}{{reason=\"{reason}\"}} {value}");
        }
    }
}

#[derive(Default)]
pub(super) struct ConnectionAdmissionRejects {
    websocket_busy: std::sync::atomic::AtomicU64,
    websocket_closed: std::sync::atomic::AtomicU64,
    tcp_busy: std::sync::atomic::AtomicU64,
    tcp_closed: std::sync::atomic::AtomicU64,
    http_busy: Arc<AtomicU64>,
}

impl ConnectionAdmissionRejects {
    pub(super) fn record(&self, protocol: ConnectionProtocol, reject: Reject) {
        let counter = match (protocol, reject) {
            (ConnectionProtocol::WebSocket, Reject::Busy) => &self.websocket_busy,
            (ConnectionProtocol::WebSocket, _) => &self.websocket_closed,
            (ConnectionProtocol::Tcp, Reject::Busy) => &self.tcp_busy,
            (ConnectionProtocol::Tcp, _) => &self.tcp_closed,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn render(&self, output: &mut String) {
        let _ = writeln!(
            output,
            "# TYPE kxed_connection_admission_reject_total counter"
        );
        for (protocol, reason, value) in [
            (
                "websocket",
                "busy",
                self.websocket_busy.load(Ordering::Relaxed),
            ),
            (
                "websocket",
                "closed",
                self.websocket_closed.load(Ordering::Relaxed),
            ),
            ("tcp", "busy", self.tcp_busy.load(Ordering::Relaxed)),
            ("tcp", "closed", self.tcp_closed.load(Ordering::Relaxed)),
            ("http", "busy", self.http_busy.load(Ordering::Relaxed)),
        ] {
            let _ = writeln!(
                output,
                "kxed_connection_admission_reject_total{{protocol=\"{protocol}\",reason=\"{reason}\"}} {value}"
            );
        }
    }
}

impl Runtime {
    /// HTTP/1 每条连接同一时刻只有一个请求，连接上限取请求容量的 2 倍，余量留给 keep-alive 空闲连接。
    pub(crate) fn http_connection_limit(&self, listener: HttpListener) -> HttpConnectionLimit {
        let requests = match listener {
            HttpListener::Business => self.http_max_in_flight,
            HttpListener::Operations => HTTP_OPERATIONS_CAPACITY,
        };
        HttpConnectionLimit::new(
            requests.saturating_mul(2),
            self.connection_admission_rejects.http_busy.clone(),
            HTTP_HEADER_READ_TIMEOUT,
        )
    }

    pub(crate) fn try_admit_http_request(
        &self,
    ) -> std::result::Result<HttpRequestAdmission, Reject> {
        Self::try_admit_http_capacity(
            &self.http_request_slots,
            &self.http_request_admission_rejects,
        )
    }

    pub(crate) fn try_admit_http_operations(
        &self,
    ) -> std::result::Result<HttpRequestAdmission, Reject> {
        Self::try_admit_http_capacity(
            &self.http_operations_slots,
            &self.http_operations_admission_rejects,
        )
    }

    /// scrape 同时持有 scrape permit 与 operations permit：scrape 总数被前者封顶，
    /// operations 预算里至少 `HTTP_PROBE_RESERVED_SLOTS` 个永远留给探针。
    pub(crate) fn try_admit_metrics_scrape(
        &self,
    ) -> std::result::Result<HttpRequestAdmission, Reject> {
        let scrape = match self.http_scrape_slots.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                self.http_operations_admission_rejects.record(Reject::Busy);
                return Err(Reject::Busy);
            }
        };
        let mut admission = self.try_admit_http_operations()?;
        admission._scrape = Some(scrape);
        Ok(admission)
    }

    fn try_admit_http_capacity(
        slots: &std::sync::Arc<tokio::sync::Semaphore>,
        rejects: &HttpRequestAdmissionRejects,
    ) -> std::result::Result<HttpRequestAdmission, Reject> {
        let permit = match slots.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(tokio::sync::TryAcquireError::NoPermits) => {
                rejects.record(Reject::Busy);
                return Err(Reject::Busy);
            }
            Err(tokio::sync::TryAcquireError::Closed) => {
                rejects.record(Reject::Closed);
                return Err(Reject::Closed);
            }
        };
        Ok(HttpRequestAdmission {
            _permit: permit,
            _scrape: None,
        })
    }

    pub(crate) fn try_admit_connection(
        &self,
        protocol: ConnectionProtocol,
    ) -> std::result::Result<ConnectionAdmission, Reject> {
        if !self.is_accepting() {
            self.connection_admission_rejects
                .record(protocol, Reject::Closed);
            return Err(Reject::Closed);
        }
        let permit = self
            .connection_slots
            .clone()
            .try_acquire_owned()
            .or_else(|error| {
                if self.completed_child_tasks.load(Ordering::Acquire) == 0 {
                    return Err(error);
                }
                self.reap_finished_child_tasks_if_hint();
                self.connection_slots.clone().try_acquire_owned()
            });
        let permit = match permit {
            Ok(permit) => permit,
            Err(_) => {
                self.connection_admission_rejects
                    .record(protocol, Reject::Busy);
                return Err(Reject::Busy);
            }
        };
        if !self.is_accepting() {
            self.connection_admission_rejects
                .record(protocol, Reject::Closed);
            return Err(Reject::Closed);
        }
        Ok(ConnectionAdmission { _permit: permit })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InternalFabricConfig;
    use std::time::Duration;

    /// 占满 operations 预算的 scrape 不能把探针一起饿死：留给 /healthz 与 /readyz 的余量
    /// 必须在 scrape 被拒之后仍然可用。
    #[tokio::test]
    async fn metrics_scrapes_stop_before_they_exhaust_the_probe_reserve() {
        let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
        let runtime = super::super::boot_runtime(config, 1, Duration::from_secs(30), None)
            .await
            .expect("runtime");

        let mut held = Vec::new();
        while let Ok(scrape) = runtime.try_admit_metrics_scrape() {
            held.push(scrape);
        }
        assert_eq!(held.len(), HTTP_SCRAPE_CAPACITY);

        for _ in 0..HTTP_PROBE_RESERVED_SLOTS {
            held.push(
                runtime
                    .try_admit_http_operations()
                    .expect("the probe reserve survives a saturated scrape channel"),
            );
        }
        assert!(runtime.render_metrics().lines().any(|line| {
            line == "kxed_http_operations_admission_reject_total{reason=\"busy\"} 1"
        }));

        drop(held);
        runtime.shutdown().await.expect("shutdown");
    }

    /// 并发 scrape 各自看到余量充足后一起取 permit，会把探针余量吃掉一部分。
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_metrics_scrapes_cannot_erode_the_probe_reserve() {
        let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
        let runtime = super::super::boot_runtime(config, 1, Duration::from_secs(30), None)
            .await
            .expect("runtime");
        let barrier = std::sync::Barrier::new(HTTP_OPERATIONS_CAPACITY);
        let admitted = std::thread::scope(|scope| {
            let workers = (0..HTTP_OPERATIONS_CAPACITY)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        runtime.try_admit_metrics_scrape().ok()
                    })
                })
                .collect::<Vec<_>>();
            workers
                .into_iter()
                .filter_map(|worker| worker.join().expect("scrape worker"))
                .collect::<Vec<_>>()
        });
        assert_eq!(admitted.len(), HTTP_SCRAPE_CAPACITY);

        let probes = (0..HTTP_PROBE_RESERVED_SLOTS)
            .map(|_| runtime.try_admit_http_operations())
            .collect::<Vec<_>>();
        assert!(
            probes.iter().all(Result::is_ok),
            "探针余量被并发 scrape 侵蚀"
        );

        drop((admitted, probes));
        runtime.shutdown().await.expect("shutdown");
    }
}
