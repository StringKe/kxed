use super::Runtime;
use crate::Reject;
use std::fmt::Write as _;
use std::sync::atomic::Ordering;

pub(crate) const CONNECTION_CAPACITY: usize = 4_096;
pub(crate) const HTTP_OPERATIONS_CAPACITY: usize = 64;

/// `/healthz` 与 `/readyz` 是编排系统判活的唯一入口，而 `/metrics` 的 permit 挂在响应体上，
/// 慢读客户端可以长期占住它。给探针留一段不可被 scrape 抢占的余量，两类 operations 请求才不会互相饿死。
pub(crate) const HTTP_PROBE_RESERVED_SLOTS: usize = 16;

#[derive(Clone, Copy)]
pub(crate) enum ConnectionProtocol {
    WebSocket,
    Tcp,
}

pub(crate) struct ConnectionAdmission {
    _permit: tokio::sync::OwnedSemaphorePermit,
}

pub(crate) struct HttpRequestAdmission {
    _permit: tokio::sync::OwnedSemaphorePermit,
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
}

impl ConnectionAdmissionRejects {
    fn record(&self, protocol: ConnectionProtocol, reject: Reject) {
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
        ] {
            let _ = writeln!(
                output,
                "kxed_connection_admission_reject_total{{protocol=\"{protocol}\",reason=\"{reason}\"}} {value}"
            );
        }
    }
}

impl Runtime {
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

    /// scrape 必须在拿 operations permit 之前被判掉：拒绝响应本身也会带上一个 permit，
    /// 在准入之后再拒等于让攻击者用 503 把整个 operations 预算占满。
    pub(crate) fn admits_metrics_scrape(&self) -> bool {
        if self.http_operations_slots.available_permits() > HTTP_PROBE_RESERVED_SLOTS {
            return true;
        }
        self.http_operations_admission_rejects.record(Reject::Busy);
        false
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
        Ok(HttpRequestAdmission { _permit: permit })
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
        while runtime.admits_metrics_scrape() {
            held.push(
                runtime
                    .try_admit_http_operations()
                    .expect("an admitted scrape holds one operations permit"),
            );
        }
        let scrapes = HTTP_OPERATIONS_CAPACITY - HTTP_PROBE_RESERVED_SLOTS;
        assert_eq!(held.len(), scrapes);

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
}
