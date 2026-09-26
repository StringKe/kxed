use crate::{
    wait_for_watch, AppErr, Datagram, DatagramReceiver, QueuedDatagram, Runtime, UdpCtx, UdpFn,
    MAX_UDP_PAYLOAD, UDP_BINDING_SHARDS, UDP_EXPIRY_BATCH, UDP_HANDLER_CAPACITY,
};
use bytes::Bytes;
use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::task::JoinHandle;

const UDP_RECEIVE_BUFFER_SIZE: usize = 65_536;

pub(crate) fn spawn_udp_writer(
    socket: Arc<tokio::net::UdpSocket>,
    mut receiver: DatagramReceiver,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(queued) = receiver.recv().await {
            let QueuedDatagram {
                src,
                bytes,
                _permits: permits,
            } = queued;
            if socket.send_to(&bytes, src).await.is_err() {
                tracing::warn!(
                    category = "io",
                    status = "failed",
                    handler = "writer",
                    protocol = "udp",
                    lifecycle = "send",
                    "protocol writer failed"
                );
            }
            drop(permits);
        }
    })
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
                        runtime.udp_drop.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    if !udp_payload_allowed(length) {
                        runtime.udp_drop.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    runtime.touch_udp(src);
                    let Some(handler) = handler.clone() else {
                        continue;
                    };
                    if handlers.len() >= UDP_HANDLER_CAPACITY {
                        runtime.udp_drop.fetch_add(1, Ordering::Relaxed);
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
                }
            };
        }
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
    let future = AssertUnwindSafe(async move { handler(datagram, ctx).await });
    match futures_util::FutureExt::catch_unwind(future).await {
        Ok(result) => UdpHandlerOutcome::Finished(result),
        Err(_) => UdpHandlerOutcome::Panicked,
    }
}

fn record_udp_handler_outcome(runtime: &Runtime, outcome: UdpHandlerOutcome) {
    match outcome {
        UdpHandlerOutcome::Finished(Ok(())) => {}
        UdpHandlerOutcome::Finished(Err(error)) => tracing::error!(
            category = "app_error",
            status = error.status().as_u16(),
            handler = "datagram",
            protocol = "udp",
            lifecycle = "finished",
            "protocol handler failed"
        ),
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

    #[test]
    fn inbound_udp_payload_uses_the_public_wire_limit() {
        assert!(udp_payload_allowed(MAX_UDP_PAYLOAD));
        assert!(!udp_payload_allowed(MAX_UDP_PAYLOAD + 1));
    }
}
