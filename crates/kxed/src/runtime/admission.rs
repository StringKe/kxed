use super::Runtime;
use crate::Reject;
use std::fmt::Write as _;
use std::sync::atomic::Ordering;

pub(crate) const CONNECTION_CAPACITY: usize = 4_096;
pub(crate) const HTTP_OPERATIONS_CAPACITY: usize = 64;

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
