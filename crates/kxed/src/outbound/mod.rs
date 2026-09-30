pub(crate) mod datagram;
mod stall;

pub(crate) use stall::render_outbound_metrics;
use stall::OUTBOUND_STALL_LIMIT;

use crate::{wait_for_watch, AppErr, ConnectionTermination, Reject};
use axum::extract::ws::Utf8Bytes;
use bytes::Bytes;
use kxed_presence::{ClientFrame, FrameRetentionLease, CONNECTION_OUTBOUND_CAPACITY};
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

pub(crate) const CONNECTION_OUTBOUND_BYTE_CAPACITY: usize = 1024 * 1024;
pub(crate) const PROCESS_OUTBOUND_BYTE_CAPACITY: usize = 64 * 1024 * 1024;

pub(crate) struct BytePermits {
    _connection: Option<tokio::sync::OwnedSemaphorePermit>,
    _process: Option<tokio::sync::OwnedSemaphorePermit>,
    _shared_process: Option<FrameRetentionLease>,
}

impl BytePermits {
    pub(crate) fn reserve(
        connection: &Arc<tokio::sync::Semaphore>,
        process: &Arc<tokio::sync::Semaphore>,
        bytes: usize,
    ) -> std::result::Result<Self, kxed_presence::FrameSendError> {
        let connection = Self::reserve_from(connection, bytes)?;
        let process = Self::reserve_from(process, bytes)?;
        Ok(Self {
            _connection: connection,
            _process: process,
            _shared_process: None,
        })
    }

    pub(crate) fn reserve_frame(
        connection: &Arc<tokio::sync::Semaphore>,
        process: &Arc<tokio::sync::Semaphore>,
        frame: &ClientFrame,
        wire_bytes: usize,
    ) -> std::result::Result<Self, kxed_presence::FrameSendError> {
        if matches!(frame, ClientFrame::Bytes(_)) {
            return Self::reserve(connection, process, wire_bytes);
        }
        let retained_bytes = frame.retained_bytes();
        let connection = Self::reserve_from(connection, retained_bytes)?;
        let shared_process =
            frame.retain_shared_bytes(|bytes| Self::reserve_from(process, bytes))?;
        Ok(Self {
            _connection: connection,
            _process: None,
            _shared_process: shared_process,
        })
    }

    async fn reserve_wait(
        connection: &Arc<tokio::sync::Semaphore>,
        process: &Arc<tokio::sync::Semaphore>,
        bytes: usize,
    ) -> std::result::Result<Self, kxed_presence::FrameSendError> {
        if bytes == 0 {
            return Ok(Self {
                _connection: None,
                _process: None,
                _shared_process: None,
            });
        }
        let bytes = u32::try_from(bytes).map_err(|_| kxed_presence::FrameSendError::Full)?;
        let connection = connection
            .clone()
            .acquire_many_owned(bytes)
            .await
            .map_err(|_| kxed_presence::FrameSendError::Closed)?;
        let process = process
            .clone()
            .acquire_many_owned(bytes)
            .await
            .map_err(|_| kxed_presence::FrameSendError::Closed)?;
        Ok(Self {
            _connection: Some(connection),
            _process: Some(process),
            _shared_process: None,
        })
    }

    fn reserve_from(
        budget: &Arc<tokio::sync::Semaphore>,
        bytes: usize,
    ) -> std::result::Result<Option<tokio::sync::OwnedSemaphorePermit>, kxed_presence::FrameSendError>
    {
        if bytes == 0 {
            return Ok(None);
        }
        let bytes = u32::try_from(bytes).map_err(|_| kxed_presence::FrameSendError::Full)?;
        budget
            .clone()
            .try_acquire_many_owned(bytes)
            .map(Some)
            .map_err(|_| kxed_presence::FrameSendError::Full)
    }
}

pub(crate) enum ConnectionFrame {
    Shared(ClientFrame),
    LocalWebSocketText(Utf8Bytes),
}

impl ConnectionFrame {
    pub(crate) fn into_binary_payload(self) -> std::result::Result<Bytes, AppErr> {
        match self {
            Self::Shared(ClientFrame::Event { body, .. } | ClientFrame::Bytes(body)) => Ok(body),
            Self::LocalWebSocketText(_) => Err(AppErr::message(
                "local WebSocket text reached a binary connection writer",
            )),
        }
    }
}

pub(crate) struct QueuedClientFrame {
    frame: ConnectionFrame,
    _permits: BytePermits,
    enqueued: Instant,
}

impl QueuedClientFrame {
    fn new(frame: ConnectionFrame, permits: BytePermits) -> Self {
        Self {
            frame,
            _permits: permits,
            enqueued: Instant::now(),
        }
    }

    pub(crate) fn into_parts(self) -> (ConnectionFrame, BytePermits) {
        (self.frame, self._permits)
    }
}

#[derive(Clone)]
pub(crate) struct ClientFrameSender {
    sender: mpsc::Sender<QueuedClientFrame>,
    connection_bytes: Arc<tokio::sync::Semaphore>,
    process_bytes: Arc<tokio::sync::Semaphore>,
    termination: Arc<ConnectionTermination>,
}

impl ClientFrameSender {
    pub(crate) fn channel(
        process_bytes: Arc<tokio::sync::Semaphore>,
        termination: Arc<ConnectionTermination>,
    ) -> (Self, ClientFrameReceiver) {
        let (sender, receiver) = mpsc::channel(CONNECTION_OUTBOUND_CAPACITY);
        (
            Self {
                sender,
                connection_bytes: Arc::new(tokio::sync::Semaphore::new(
                    CONNECTION_OUTBOUND_BYTE_CAPACITY,
                )),
                process_bytes,
                termination,
            },
            ClientFrameReceiver {
                receiver,
                evicted: false,
            },
        )
    }

    pub(crate) fn try_send_admitted(
        &self,
        frame: ClientFrame,
        wire_bytes: usize,
    ) -> std::result::Result<(), kxed_presence::FrameSendError> {
        let permits = BytePermits::reserve_frame(
            &self.connection_bytes,
            &self.process_bytes,
            &frame,
            wire_bytes,
        )?;
        self.try_send_connection_frame(ConnectionFrame::Shared(frame), permits)
    }

    pub(crate) fn try_send_local_websocket_text(
        &self,
        text: Utf8Bytes,
    ) -> std::result::Result<(), kxed_presence::FrameSendError> {
        let wire_bytes = text.len();
        let permits =
            BytePermits::reserve(&self.connection_bytes, &self.process_bytes, wire_bytes)?;
        self.try_send_connection_frame(ConnectionFrame::LocalWebSocketText(text), permits)
    }

    pub(crate) async fn send_local_websocket_text(
        &self,
        text: Utf8Bytes,
    ) -> std::result::Result<(), kxed_presence::FrameSendError> {
        let permits =
            BytePermits::reserve_wait(&self.connection_bytes, &self.process_bytes, text.len())
                .await?;
        self.sender
            .send(QueuedClientFrame::new(
                ConnectionFrame::LocalWebSocketText(text),
                permits,
            ))
            .await
            .map_err(|_| kxed_presence::FrameSendError::Closed)
    }

    fn try_send_connection_frame(
        &self,
        frame: ConnectionFrame,
        permits: BytePermits,
    ) -> std::result::Result<(), kxed_presence::FrameSendError> {
        self.sender
            .try_send(QueuedClientFrame::new(frame, permits))
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => kxed_presence::FrameSendError::Full,
                mpsc::error::TrySendError::Closed(_) => kxed_presence::FrameSendError::Closed,
            })
    }
}

impl kxed_presence::FrameSink for ClientFrameSender {
    fn try_send(
        &self,
        frame: ClientFrame,
        wire_bytes: usize,
    ) -> std::result::Result<(), kxed_presence::FrameSendError> {
        if self.termination.is_requested() {
            return Err(kxed_presence::FrameSendError::Closed);
        }
        self.try_send_admitted(frame, wire_bytes)
    }

    fn is_closed(&self) -> bool {
        self.termination.is_requested() || self.sender.is_closed()
    }

    /// 单登录闸门抢占旧连接时只摘路由不够：socket 还在，客户端仍能继续收发。
    /// 请求 termination 才能让读写循环收口并真正关闭这条连接。
    fn close(&self) {
        self.termination.request();
    }
}

pub(crate) struct ClientFrameReceiver {
    receiver: mpsc::Receiver<QueuedClientFrame>,
    evicted: bool,
}

impl ClientFrameReceiver {
    /// 队首帧排队超过 `OUTBOUND_STALL_LIMIT` 说明对端读得比积压慢：单次写期限管不到这种逐帧都能写完的慢读连接，
    /// 它们会长期占住进程出站预算。此后本接收端只返回 `None`，writer 收尾并由 owner 关闭连接。
    fn fresh(&mut self, queued: QueuedClientFrame) -> Option<QueuedClientFrame> {
        if self.evicted {
            return None;
        }
        if queued.enqueued.elapsed() <= OUTBOUND_STALL_LIMIT {
            return Some(queued);
        }
        self.evicted = true;
        self.receiver.close();
        stall::record_eviction();
        tracing::warn!(
            category = "overload",
            status = "evicted",
            handler = "writer",
            "outbound queue made no progress within the stall limit; closing the connection"
        );
        None
    }

    pub(crate) async fn recv(&mut self) -> Option<QueuedClientFrame> {
        if self.evicted {
            return None;
        }
        let queued = self.receiver.recv().await?;
        self.fresh(queued)
    }

    pub(crate) fn try_recv_ready(&mut self) -> Option<QueuedClientFrame> {
        let queued = self.receiver.try_recv().ok()?;
        self.fresh(queued)
    }

    pub(crate) async fn recv_or_terminate(
        &mut self,
        termination: &mut watch::Receiver<bool>,
    ) -> Option<QueuedClientFrame> {
        if *termination.borrow() {
            self.receiver.close();
            return self.recv().await;
        }
        tokio::select! {
            biased;
            _ = wait_for_watch(termination) => {
                self.receiver.close();
                self.recv().await
            }
            frame = self.recv() => frame,
        }
    }

    #[cfg(test)]
    pub(crate) fn try_recv(
        &mut self,
    ) -> std::result::Result<ClientFrame, mpsc::error::TryRecvError> {
        self.receiver
            .try_recv()
            .map(|queued| match queued.into_parts().0 {
                ConnectionFrame::Shared(frame) => frame,
                ConnectionFrame::LocalWebSocketText(_) => {
                    panic!("test helper expected a shared client frame")
                }
            })
    }

    #[cfg(test)]
    pub(crate) fn try_recv_websocket_text(
        &mut self,
    ) -> std::result::Result<Utf8Bytes, mpsc::error::TryRecvError> {
        self.receiver
            .try_recv()
            .map(|queued| match queued.into_parts().0 {
                ConnectionFrame::LocalWebSocketText(text) => text,
                ConnectionFrame::Shared(_) => {
                    panic!("test helper expected local WebSocket text")
                }
            })
    }
}

pub(crate) fn frame_send_reject(error: kxed_presence::FrameSendError) -> Reject {
    match error {
        kxed_presence::FrameSendError::Full => Reject::Busy,
        kxed_presence::FrameSendError::Closed => Reject::Closed,
    }
}
