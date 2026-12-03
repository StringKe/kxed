use crate::mesh::error::MeshError;
use crate::mesh::protocol::MeshFrame;
use crate::mesh::session::{PeerSession, SessionShared};
use crate::mesh::stream::MeshStream;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;

fn try_acquire_outbound(shared: &SessionShared) -> Result<(), MeshError> {
    if shared.closed.is_cancelled() {
        return Err(MeshError::ConnectionLost {
            peer: shared.peer_slug.clone(),
            reason: "session closed".to_owned(),
        });
    }
    let mut current = shared.in_flight.load(Ordering::Acquire);
    loop {
        if current >= shared.max_in_flight {
            return Err(MeshError::Overloaded {
                peer: shared.peer_slug.clone(),
            });
        }
        match shared.in_flight.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return Ok(()),
            Err(observed) => current = observed,
        }
    }
}

/// 保证调用 future 被 drop 或超时时自动发送 `Cancel { id }` 并回收在途计数。
struct CallGuard {
    shared: Arc<SessionShared>,
    id: u64,
    completed: bool,
}

impl CallGuard {
    fn disarm(&mut self) {
        self.completed = true;
    }
}

fn enqueue_outbound(shared: &SessionShared, frame: MeshFrame) -> Result<(), MeshError> {
    match shared.frame_tx.try_send(frame) {
        Ok(()) => Ok(()),
        Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => Err(MeshError::Overloaded {
            peer: shared.peer_slug.clone(),
        }),
        Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => Err(MeshError::ConnectionLost {
            peer: shared.peer_slug.clone(),
            reason: "session writer closed".to_owned(),
        }),
    }
}

impl Drop for CallGuard {
    fn drop(&mut self) {
        self.shared.pending_calls.lock().remove(&self.id);
        self.shared.in_flight.fetch_sub(1, Ordering::AcqRel);
        if !self.completed {
            let _ = self
                .shared
                .frame_tx
                .try_send(MeshFrame::Cancel { id: self.id });
        }
    }
}

struct AckGuard {
    shared: Arc<SessionShared>,
    id: u64,
}

impl Drop for AckGuard {
    fn drop(&mut self) {
        self.shared.pending_acks.lock().remove(&self.id);
        self.shared.in_flight.fetch_sub(1, Ordering::AcqRel);
    }
}

impl PeerSession {
    /// 发起同步 RPC 调用，支持超时与 drop 自动发送 `Cancel { id }`。
    pub(crate) async fn call(
        &self,
        method: &str,
        payload: Vec<u8>,
        timeout: Duration,
        meta: Vec<(String, String)>,
    ) -> Result<Vec<u8>, MeshError> {
        if payload.len() >= self.shared.max_frame_bytes {
            return Err(MeshError::FrameTooLarge {
                size: payload.len(),
                limit: self.shared.max_frame_bytes,
            });
        }
        try_acquire_outbound(&self.shared)?;

        let id = self.alloc_stream_id();
        let (tx, rx) = oneshot::channel();
        self.shared.pending_calls.lock().insert(id, tx);
        let mut guard = CallGuard {
            shared: Arc::clone(&self.shared),
            id,
            completed: false,
        };

        let deadline_ms = timeout.as_millis().min(u64::MAX as u128) as u64;
        if let Err(err) = enqueue_outbound(
            &self.shared,
            MeshFrame::Call {
                id,
                method: method.to_owned(),
                payload,
                deadline_ms,
                meta,
            },
        ) {
            guard.disarm();
            return Err(err);
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(Ok(bytes))) => {
                guard.disarm();
                metrics::counter!("kxed_mesh_calls_total", "direction" => "outbound", "outcome" => "ok")
                    .increment(1);
                Ok(bytes)
            }
            Ok(Ok(Err(remote))) => {
                guard.disarm();
                if remote.code == "mesh_connection_lost" {
                    return Err(MeshError::ConnectionLost {
                        peer: self.shared.peer_slug.clone(),
                        reason: remote.message,
                    });
                }
                metrics::counter!("kxed_mesh_calls_total", "direction" => "outbound", "outcome" => "error")
                    .increment(1);
                Err(MeshError::from_remote(
                    &self.shared.peer_slug,
                    method,
                    remote,
                ))
            }
            Ok(Err(_)) => {
                guard.disarm();
                Err(MeshError::ConnectionLost {
                    peer: self.shared.peer_slug.clone(),
                    reason: "reply channel dropped".to_owned(),
                })
            }
            Err(_) => {
                metrics::counter!("kxed_mesh_calls_total", "direction" => "outbound", "outcome" => "timeout")
                    .increment(1);
                Err(MeshError::Timeout {
                    peer: self.shared.peer_slug.clone(),
                    method: method.to_owned(),
                })
            }
        }
    }

    /// 发起异步通知；`ack = true` 时等待对端回发 `Ack`。
    pub(crate) async fn notify(
        &self,
        topic: &str,
        payload: Vec<u8>,
        ack: bool,
        timeout: Duration,
        meta: Vec<(String, String)>,
    ) -> Result<(), MeshError> {
        if payload.len() >= self.shared.max_frame_bytes {
            return Err(MeshError::FrameTooLarge {
                size: payload.len(),
                limit: self.shared.max_frame_bytes,
            });
        }
        let ack_label = if ack { "true" } else { "false" };
        metrics::counter!("kxed_mesh_notifies_total", "direction" => "outbound", "ack" => ack_label)
            .increment(1);

        let id = self.alloc_stream_id();
        if !ack {
            return enqueue_outbound(
                &self.shared,
                MeshFrame::Notify {
                    id,
                    topic: topic.to_owned(),
                    payload,
                    ack: false,
                    meta,
                },
            );
        }

        try_acquire_outbound(&self.shared)?;
        let (tx, rx) = oneshot::channel();
        self.shared.pending_acks.lock().insert(id, tx);
        let _guard = AckGuard {
            shared: Arc::clone(&self.shared),
            id,
        };

        enqueue_outbound(
            &self.shared,
            MeshFrame::Notify {
                id,
                topic: topic.to_owned(),
                payload,
                ack: true,
                meta,
            },
        )?;

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(None)) => Ok(()),
            Ok(Ok(Some(remote))) => {
                if remote.code == "mesh_connection_lost" {
                    return Err(MeshError::ConnectionLost {
                        peer: self.shared.peer_slug.clone(),
                        reason: remote.message,
                    });
                }
                Err(MeshError::from_remote(
                    &self.shared.peer_slug,
                    topic,
                    remote,
                ))
            }
            Ok(Err(_)) => Err(MeshError::ConnectionLost {
                peer: self.shared.peer_slug.clone(),
                reason: "ack channel dropped".to_owned(),
            }),
            Err(_) => Err(MeshError::Timeout {
                peer: self.shared.peer_slug.clone(),
                method: topic.to_owned(),
            }),
        }
    }

    /// 打开一条双向实时流并返回本地 [`MeshStream`]。
    pub(crate) async fn open_stream(
        &self,
        method: &str,
        payload: Vec<u8>,
        meta: Vec<(String, String)>,
    ) -> Result<MeshStream, MeshError> {
        if payload.len() >= self.shared.max_frame_bytes {
            return Err(MeshError::FrameTooLarge {
                size: payload.len(),
                limit: self.shared.max_frame_bytes,
            });
        }
        try_acquire_outbound(&self.shared)?;
        metrics::counter!("kxed_mesh_streams_total", "direction" => "outbound").increment(1);

        let id = self.alloc_stream_id();
        let initial_credits = self.shared.stream_initial_credits.max(1);
        let shared_for_drop = Arc::clone(&self.shared);
        let (stream, entry) = MeshStream::new(
            id,
            self.shared.frame_tx.clone(),
            initial_credits,
            self.shared.max_frame_bytes,
            Box::new(move || {
                shared_for_drop.streams.lock().remove(&id);
                shared_for_drop.in_flight.fetch_sub(1, Ordering::AcqRel);
            }),
        );
        self.shared.streams.lock().insert(id, entry);

        enqueue_outbound(
            &self.shared,
            MeshFrame::StreamOpen {
                id,
                method: method.to_owned(),
                payload,
                initial_credits,
                meta,
            },
        )?;
        Ok(stream)
    }
}
