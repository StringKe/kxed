use super::Runtime;
use super::metrics::http::HttpRequestAdmissionRejects;
use super::metrics::shutdown::ShutdownSurface;
use super::metrics::write_family;
use super::source_quota::SourcePermit;
use kxed_runtime::fabric::Reject;
use std::fmt::Write as _;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) const HTTP_OPERATIONS_CAPACITY: usize = 64;

/// `/healthz` 与 `/readyz` 是编排系统判活的唯一入口，而 `/metrics` 的 permit 挂在响应体上，慢读客户端可以长期占住它；给探针留一段不可被 scrape 抢占的余量，两类 operations 请求才不会互相饿死。
pub(crate) const HTTP_PROBE_RESERVED_SLOTS: usize = 16;
/// scrape 另占一个独立信号量：先查余量再取 permit 的两步在并发下会侵蚀探针余量。
pub(crate) const HTTP_SCRAPE_CAPACITY: usize = HTTP_OPERATIONS_CAPACITY - HTTP_PROBE_RESERVED_SLOTS;

/// SSE 与流式 gRPC 不升级连接，但响应一直持有 request permit，与 WebSocket 一样按连接计入来源配额。
#[derive(Clone, Copy)]
pub(crate) enum ConnectionProtocol {
    WebSocket = 0,
    Tcp = 1,
    Sse = 2,
    GrpcStream = 3,
}

const PROTOCOLS: [ConnectionProtocol; 4] = [
    ConnectionProtocol::WebSocket,
    ConnectionProtocol::Tcp,
    ConnectionProtocol::Sse,
    ConnectionProtocol::GrpcStream,
];

impl ConnectionProtocol {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::WebSocket => "websocket",
            Self::Tcp => "tcp",
            Self::Sse => "sse",
            Self::GrpcStream => "grpc_stream",
        }
    }
}

/// 连接准入的拒绝原因。`SourceBusy` 只限一个来源，WebSocket 据此返回 429 而不是 503。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConnectionReject {
    Busy,
    SourceBusy,
    Closed,
}

pub(crate) struct ConnectionAdmission {
    _permit: tokio::sync::OwnedSemaphorePermit,
    source: Option<SourcePermit>,
}

impl ConnectionAdmission {
    /// 全局名额随任务句柄等到回收时才归还；来源名额没有回收触发点，连接结束就要还。
    pub(crate) fn release_source(&mut self) {
        self.source = None;
    }
}

pub(crate) struct HttpRequestAdmission {
    _permit: tokio::sync::OwnedSemaphorePermit,
    _scrape: Option<tokio::sync::OwnedSemaphorePermit>,
}

#[derive(Default)]
pub(super) struct ConnectionAdmissionRejects {
    by_protocol: [[AtomicU64; 3]; PROTOCOLS.len()],
    pub(super) http_busy: Arc<AtomicU64>,
}

const REJECT_REASONS: [(ConnectionReject, &str); 3] = [
    (ConnectionReject::Busy, "busy"),
    (ConnectionReject::Closed, "closed"),
    (ConnectionReject::SourceBusy, "source_busy"),
];

impl ConnectionAdmissionRejects {
    pub(super) fn record(&self, protocol: ConnectionProtocol, reject: ConnectionReject) {
        let counters = &self.by_protocol[protocol as usize];
        let index = REJECT_REASONS
            .iter()
            .position(|(reason, _)| *reason == reject)
            .expect("every reject reason has a counter");
        counters[index].fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn render(&self, output: &mut String) {
        let name = "kxed_connection_admission_reject_total";
        write_family(
            output,
            name,
            "counter",
            "WebSocket, business TCP, SSE, streaming gRPC and HTTP connections refused at admission.",
        );
        for (protocol, counters) in PROTOCOLS.iter().zip(&self.by_protocol) {
            let protocol = protocol.label();
            for ((_, reason), counter) in REJECT_REASONS.iter().zip(counters) {
                let value = counter.load(Ordering::Relaxed);
                let _ = writeln!(
                    output,
                    "{name}{{protocol=\"{protocol}\",reason=\"{reason}\"}} {value}"
                );
            }
        }
        let value = self.http_busy.load(Ordering::Relaxed);
        let _ = writeln!(
            output,
            "{name}{{protocol=\"http\",reason=\"busy\"}} {value}"
        );
    }
}

impl Runtime {
    pub(crate) fn record_http_response(&self, status: kxed_core::http::StatusCode) {
        let class = usize::from(status.as_u16() / 100).clamp(1, 5) - 1;
        self.http_responses.0[class].fetch_add(1, Ordering::Relaxed);
    }

    /// 停机取消 HTTP 连接之后丢弃的请求归 shutdown_abort，其余都是对端先断开。
    pub(crate) fn record_http_request_abandon(&self) {
        let counter = if self.http_connection_cancel.is_cancelled() {
            self.shutdown_metrics.cancelled(ShutdownSurface::Http);
            &self.http_request_abandons.shutdown_abort
        } else {
            &self.http_request_abandons.client_gone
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

    /// `/metrics` 与 `/stat` 这两类运维快照同时持有 scrape permit 与 operations permit：快照总数被前者封顶，operations 预算里至少 `HTTP_PROBE_RESERVED_SLOTS` 个永远留给探针。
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

    /// 先取来源名额再取全局槽：单个来源占满自己的名额时不会再去挤占全局槽。
    /// `source` 为 `None` 只出现在没有对端地址的测试路径。
    pub(crate) fn try_admit_connection(
        &self,
        protocol: ConnectionProtocol,
        source: Option<IpAddr>,
    ) -> std::result::Result<ConnectionAdmission, ConnectionReject> {
        let rejected = |reject| {
            self.connection_admission_rejects.record(protocol, reject);
            if reject == ConnectionReject::Closed && self.is_stopping() {
                self.shutdown_metrics.rejected(match protocol {
                    ConnectionProtocol::Tcp => ShutdownSurface::Tcp,
                    ConnectionProtocol::WebSocket => ShutdownSurface::Ws,
                    ConnectionProtocol::Sse | ConnectionProtocol::GrpcStream => {
                        ShutdownSurface::Http
                    }
                });
            }
            Err(reject)
        };
        if !self.is_accepting() {
            return rejected(ConnectionReject::Closed);
        }
        let source = match source.map(|ip| self.source_quota.try_acquire(ip)) {
            None | Some(Ok(None)) => None,
            Some(Ok(Some(permit))) => Some(permit),
            Some(Err(())) => return rejected(ConnectionReject::SourceBusy),
        };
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
        let Ok(permit) = permit else {
            return rejected(ConnectionReject::Busy);
        };
        if !self.is_accepting() {
            return rejected(ConnectionReject::Closed);
        }
        Ok(ConnectionAdmission {
            _permit: permit,
            source,
        })
    }

    /// 只读余量、不回收也不计数，供热路径先排除余量充足的绝大多数情况。
    pub(crate) fn connection_slots_may_be_exhausted(&self) -> bool {
        self.connection_slots.available_permits() == 0
    }

    /// 只看余量不占槽：upgrade 在进用户 pipeline 前据此提前拒绝，占槽仍由 `try_admit_connection` 完成。
    pub(crate) fn connection_slots_exhausted(&self, protocol: ConnectionProtocol) -> bool {
        let exhausted = self.connection_slots.available_permits() == 0
            && (self.completed_child_tasks.load(Ordering::Acquire) == 0
                || self.reap_finished_child_tasks_if_hint() == 0
                || self.connection_slots.available_permits() == 0);
        if exhausted {
            self.connection_admission_rejects
                .record(protocol, ConnectionReject::Busy);
        }
        exhausted
    }

    pub(crate) fn connections_open(&self) -> usize {
        self.connection_capacity
            .saturating_sub(self.connection_slots.available_permits())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_runtime::fabric::FabricSettings as InternalFabricConfig;
    use std::time::Duration;

    /// 占满 operations 预算的 scrape 不能把探针一起饿死：留给 /healthz 与 /readyz 的余量必须在 scrape 被拒之后仍然可用。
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
            line == "kxed_http_operation_admission_reject_total{reason=\"busy\"} 1"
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
