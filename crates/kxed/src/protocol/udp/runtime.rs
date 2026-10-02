use crate::protocol::connection::log_protocol_error;
use crate::runtime::UdpDropReason;
use crate::{
    wait_for_watch, AppErr, Datagram, DatagramReceiver, QueuedDatagram, Runtime, UdpCtx, UdpFn,
    MAX_UDP_PAYLOAD, UDP_BINDING_SHARDS, UDP_EXPIRY_BATCH, UDP_HANDLER_CAPACITY,
};
use bytes::Bytes;
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::task::JoinHandle;

const UDP_RECEIVE_BUFFER_SIZE: usize = 65_536;

pub(crate) fn spawn_udp_writer(
    socket: Arc<tokio::net::UdpSocket>,
    mut receiver: DatagramReceiver,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut failures = SendFailures::default();
        while let Some(queued) = receiver.recv().await {
            let QueuedDatagram {
                src,
                bytes,
                _permits: permits,
            } = queued;
            if let Err(error) = socket.send_to(&bytes, src).await {
                failures.record(error.kind(), tokio::time::Instant::now());
            }
            drop(permits);
        }
    })
}

/// 本端资源错误（ENOBUFS、EMFILE 一类）随流量放大，WARN 每个窗口至多一条，其余计入下一条的 `suppressed`。
const SEND_FAILURE_WARN_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Default)]
struct SendFailures {
    last_warn: Option<tokio::time::Instant>,
    suppressed: u64,
}

impl SendFailures {
    fn record(&mut self, kind: std::io::ErrorKind, now: tokio::time::Instant) {
        if peer_unreachable(kind) {
            tracing::debug!(
                category = "io",
                status = "failed",
                handler = "writer",
                protocol = "udp",
                lifecycle = "send",
                kind = ?kind,
                "peer is unreachable; datagram dropped"
            );
            return;
        }
        let quiet = self
            .last_warn
            .is_some_and(|last| now.duration_since(last) < SEND_FAILURE_WARN_INTERVAL);
        if quiet {
            self.suppressed += 1;
            return;
        }
        tracing::warn!(
            category = "io",
            status = "failed",
            handler = "writer",
            protocol = "udp",
            lifecycle = "send",
            kind = ?kind,
            suppressed = self.suppressed,
            "protocol writer failed"
        );
        self.last_warn = Some(now);
        self.suppressed = 0;
    }
}

/// UDP 无连接，对端端口关闭或路由失效时内核把 ICMP 报告成下一次 `send_to` 的错误，只属于那一个对端。
fn peer_unreachable(kind: std::io::ErrorKind) -> bool {
    matches!(
        kind,
        std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::HostUnreachable
            | std::io::ErrorKind::NetworkUnreachable
    )
}

struct UdpCleanup(Arc<Runtime>);

impl Drop for UdpCleanup {
    fn drop(&mut self) {
        self.0.clear_udp_bindings();
    }
}

pub(crate) fn spawn_udp_receive(
    socket: Arc<tokio::net::UdpSocket>,
    handler: Option<UdpFn>,
    runtime: Arc<Runtime>,
) -> JoinHandle<()> {
    let mut shutdown = runtime.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let _cleanup = UdpCleanup(runtime.clone());
        let mut buffer = vec![0_u8; UDP_RECEIVE_BUFFER_SIZE];
        let mut handlers = FuturesUnordered::new();
        let mut receiving = true;
        let mut paused_until = None;
        loop {
            if !receiving && handlers.is_empty() {
                break;
            }
            tokio::select! {
                biased;
                _ = wait_for_watch(&mut shutdown), if receiving => receiving = false,
                Some(outcome) = handlers.next(), if !handlers.is_empty() => {
                    record_udp_handler_outcome(&runtime, outcome);
                    runtime.udp_inbound.set_in_flight(handlers.len());
                }
                () = sleep_until(paused_until), if receiving && paused_until.is_some() => paused_until = None,
                received = socket.recv_from(&mut buffer), if receiving && paused_until.is_none() => {
                    let (length, src) = match received {
                        Ok(received) => received,
                        Err(error) => {
                            // 退避期间仍驱动已派发的 handler，只暂停接收。
                            paused_until = crate::protocol::accept::backoff(&error, "udp", "receive")
                                .map(|delay| tokio::time::Instant::now() + delay);
                            continue;
                        }
                    };
                    if !runtime.is_accepting() {
                        runtime.udp_inbound.record_drop(UdpDropReason::NotAccepting);
                        continue;
                    }
                    if !udp_payload_allowed(length) {
                        runtime.udp_inbound.record_drop(UdpDropReason::TooLarge);
                        continue;
                    }
                    runtime.touch_udp(src);
                    let Some(handler) = handler.clone() else {
                        continue;
                    };
                    if handlers.len() >= UDP_HANDLER_CAPACITY {
                        runtime.udp_inbound.record_drop(UdpDropReason::HandlerCapacity);
                        continue;
                    }
                    let ctx = UdpCtx {
                        runtime: Arc::downgrade(&runtime),
                        src,
                    };
                    let datagram = Datagram {
                        src,
                        bytes: Bytes::copy_from_slice(&buffer[..length]),
                    };
                    handlers.push(run_udp_handler(handler, datagram, ctx));
                    runtime.udp_inbound.set_in_flight(handlers.len());
                }
            };
        }
        runtime.udp_inbound.set_in_flight(0);
    })
}

fn udp_payload_allowed(length: usize) -> bool {
    length <= MAX_UDP_PAYLOAD
}

async fn sleep_until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

enum UdpHandlerOutcome {
    Finished(std::result::Result<(), AppErr>),
    Panicked,
}

async fn run_udp_handler(handler: UdpFn, datagram: Datagram, ctx: UdpCtx) -> UdpHandlerOutcome {
    // handler 在 `async move` 之前的同步段也是用户代码，推迟到首次 poll 才能落进作用域与 catch_unwind。
    let future = AssertUnwindSafe(kxed_core::within_handler_future(async move {
        handler(datagram, ctx).await
    }));
    match futures_util::FutureExt::catch_unwind(future).await {
        Ok(result) => UdpHandlerOutcome::Finished(result),
        Err(_) => UdpHandlerOutcome::Panicked,
    }
}

fn record_udp_handler_outcome(runtime: &Runtime, outcome: UdpHandlerOutcome) {
    match outcome {
        UdpHandlerOutcome::Finished(Ok(())) => {}
        UdpHandlerOutcome::Finished(Err(error)) => {
            log_protocol_error("udp", "datagram", "finished", None, &error)
        }
        UdpHandlerOutcome::Panicked => runtime.handler_panicked("udp", "datagram"),
    }
}

pub(crate) fn spawn_udp_expirer(runtime: Weak<Runtime>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let Some(strong) = runtime.upgrade() else {
            return;
        };
        let interval = strong
            .udp_idle_timeout
            .checked_div((UDP_BINDING_SHARDS * 2) as u32)
            .unwrap_or(Duration::from_millis(10))
            .clamp(Duration::from_millis(10), Duration::from_secs(1));
        let mut shutdown = strong.shutdown_tx.subscribe();
        drop(strong);
        let mut shard = 0;
        let mut expired = Vec::with_capacity(UDP_EXPIRY_BATCH);
        loop {
            tokio::select! {
                _ = tokio::time::sleep(interval) => {}
                _ = wait_for_watch(&mut shutdown) => break,
            }
            let Some(strong) = runtime.upgrade() else {
                break;
            };
            let saturated = strong.collect_expired_udp(shard, &mut expired);
            strong.finish_expired_udp(&mut expired);
            if !saturated {
                shard = (shard + 1) % UDP_BINDING_SHARDS;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn inbound_udp_payload_uses_the_public_wire_limit() {
        assert!(udp_payload_allowed(MAX_UDP_PAYLOAD));
        assert!(!udp_payload_allowed(MAX_UDP_PAYLOAD + 1));
    }

    #[tokio::test(start_paused = true)]
    async fn send_failures_warn_only_for_local_errors_and_at_most_once_per_window() {
        use crate::protocol::test_support::EventCount;
        use std::io::ErrorKind;
        let (subscriber, warnings) = EventCount::at(tracing::Level::WARN);
        let _subscriber = tracing::subscriber::set_default(subscriber);
        tracing::callsite::rebuild_interest_cache();
        let warned = || warnings.load(Ordering::SeqCst);
        let mut failures = SendFailures::default();
        let start = tokio::time::Instant::now();
        for kind in [
            ErrorKind::ConnectionRefused,
            ErrorKind::HostUnreachable,
            ErrorKind::NetworkUnreachable,
        ] {
            failures.record(kind, start);
        }
        assert_eq!(warned(), 0, "peer and route failures stay at DEBUG");
        for _ in 0..5 {
            failures.record(ErrorKind::OutOfMemory, start);
        }
        assert_eq!(warned(), 1);
        assert_eq!(failures.suppressed, 4);
        failures.record(ErrorKind::OutOfMemory, start + SEND_FAILURE_WARN_INTERVAL);
        assert_eq!(warned(), 2);
        assert_eq!(failures.suppressed, 0);
    }
}
