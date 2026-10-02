use super::Runtime;
use crate::Reject;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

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

/// HTTP handler 的 `Err` 由状态码表达、框架不另写日志，依赖故障期间的 5xx 比例只能从这里看到。
#[derive(Default)]
pub(super) struct HttpResponseClasses([AtomicU64; 5]);

impl HttpResponseClasses {
    pub(super) fn render(&self, output: &mut String) {
        let _ = writeln!(output, "# TYPE kxed_http_responses_total counter");
        for (index, counter) in self.0.iter().enumerate() {
            let value = counter.load(Ordering::Relaxed);
            let class = index + 1;
            let _ = writeln!(
                output,
                "kxed_http_responses_total{{class=\"{class}xx\"}} {value}"
            );
        }
    }
}

/// 响应产生前连接就被关闭的请求没有状态码可归类；依赖故障拖慢 handler、客户端或 LB 先放弃时，只有这里留痕。
#[derive(Default)]
pub(super) struct HttpAbandonedRequests {
    client_gone: AtomicU64,
    shutdown_abort: AtomicU64,
}

impl HttpAbandonedRequests {
    pub(super) fn render(&self, output: &mut String) {
        let _ = writeln!(output, "# TYPE kxed_http_requests_abandoned_total counter");
        for (reason, value) in [
            ("client_gone", self.client_gone.load(Ordering::Relaxed)),
            (
                "shutdown_abort",
                self.shutdown_abort.load(Ordering::Relaxed),
            ),
        ] {
            let _ = writeln!(
                output,
                "kxed_http_requests_abandoned_total{{reason=\"{reason}\"}} {value}"
            );
        }
    }
}

#[derive(Default)]
pub(super) struct ConnectionAdmissionRejects {
    websocket_busy: std::sync::atomic::AtomicU64,
    websocket_closed: std::sync::atomic::AtomicU64,
    tcp_busy: std::sync::atomic::AtomicU64,
    tcp_closed: std::sync::atomic::AtomicU64,
    pub(super) http_busy: Arc<AtomicU64>,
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
    pub(crate) fn record_http_response(&self, status: axum::http::StatusCode) {
        let class = usize::from(status.as_u16() / 100).clamp(1, 5) - 1;
        self.http_responses.0[class].fetch_add(1, Ordering::Relaxed);
    }

    /// 停机取消 HTTP 连接之后丢弃的请求归 shutdown_abort，其余都是对端先断开。
    pub(crate) fn record_http_abandoned(&self) {
        let counter = if self.http_connection_cancel.is_cancelled() {
            &self.http_abandoned.shutdown_abort
        } else {
            &self.http_abandoned.client_gone
        };
        counter.fetch_add(1, Ordering::Relaxed);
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

    /// 只看余量不占槽：upgrade 在进用户 pipeline 前据此提前拒绝，占槽仍由 `try_admit_connection` 完成。
    pub(crate) fn connection_slots_exhausted(&self, protocol: ConnectionProtocol) -> bool {
        let exhausted = self.connection_slots.available_permits() == 0
            && (self.completed_child_tasks.load(Ordering::Acquire) == 0
                || self.reap_finished_child_tasks_if_hint() == 0
                || self.connection_slots.available_permits() == 0);
        if exhausted {
            self.connection_admission_rejects
                .record(protocol, Reject::Busy);
        }
        exhausted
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
