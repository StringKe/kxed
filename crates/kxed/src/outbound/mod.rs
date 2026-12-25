mod budget;
pub(crate) mod datagram;
mod receiver;
mod stall;

pub(crate) use budget::BytePermits;
pub(crate) use receiver::ClientFrameReceiver;
#[cfg(test)]
pub(crate) use stall::OUTBOUND_STALL_LIMIT;
pub(crate) use stall::render_outbound_metrics;

use crate::AppErr;
use crate::connection::ConnectionTermination;
use bytes::Bytes;
use kxed_core::http::ws::Utf8Bytes;
use kxed_runtime::fabric::Reject;
use kxed_runtime::presence::{CONNECTION_OUTBOUND_CAPACITY, ClientFrame};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::time::Instant;

pub(crate) const CONNECTION_OUTBOUND_BYTE_CAPACITY: usize = 1024 * 1024;
pub(crate) const PROCESS_OUTBOUND_BYTE_CAPACITY: usize = 64 * 1024 * 1024;
/// 进程预算余量低于保留区即进入紧张状态；推导见 docs/concepts/DESIGN.md 的出站公平份额一节。
pub(crate) const PROCESS_OUTBOUND_RESERVE: usize = PROCESS_OUTBOUND_BYTE_CAPACITY / 4;
pub(crate) const CONNECTION_OUTBOUND_FAIR_SHARE: usize = 256 * 1024;

pub(crate) enum ConnectionFrame {
    Shared(ClientFrame),
    LocalWebSocketText(Utf8Bytes),
}

impl ConnectionFrame {
    pub(crate) fn into_binary_payload(self) -> std::result::Result<Bytes, AppErr> {
        match self {
            Self::Shared(ClientFrame::Event { body, .. } | ClientFrame::Bytes(body)) => Ok(body),
            Self::LocalWebSocketText(_) => Err(AppErr::invariant(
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
        let connection_bytes = Arc::new(tokio::sync::Semaphore::new(
            CONNECTION_OUTBOUND_BYTE_CAPACITY,
        ));
        (
            Self {
                sender,
                connection_bytes: connection_bytes.clone(),
                process_bytes,
                termination,
            },
            ClientFrameReceiver::new(receiver, connection_bytes),
        )
    }

    /// 进程出站预算低于保留线时，积压已达公平份额的连接拒绝新帧入队，将保留区留给低积压连接，防止少数慢读连接各占满 1MiB 而饿死其余连接。
    fn admit_fair_share(&self) -> std::result::Result<(), kxed_runtime::presence::FrameSendError> {
        let retained =
            CONNECTION_OUTBOUND_BYTE_CAPACITY - self.connection_bytes.available_permits();
        if retained >= CONNECTION_OUTBOUND_FAIR_SHARE
            && self.process_bytes.available_permits() < PROCESS_OUTBOUND_RESERVE
        {
            return Err(kxed_runtime::presence::FrameSendError::Full);
        }
        Ok(())
    }

    pub(crate) fn try_send_admitted(
        &self,
        frame: ClientFrame,
        wire_bytes: usize,
    ) -> std::result::Result<(), kxed_runtime::presence::FrameSendError> {
        self.admit_fair_share()?;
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
    ) -> std::result::Result<(), kxed_runtime::presence::FrameSendError> {
        self.admit_fair_share()?;
        let wire_bytes = text.len();
        let permits =
            BytePermits::reserve(&self.connection_bytes, &self.process_bytes, wire_bytes)?;
        self.try_send_connection_frame(ConnectionFrame::LocalWebSocketText(text), permits)
    }

    pub(crate) async fn send_local_websocket_text(
        &self,
        text: Utf8Bytes,
    ) -> std::result::Result<(), kxed_runtime::presence::FrameSendError> {
        let permits = BytePermits::reserve_wait(
            &self.connection_bytes,
            &self.process_bytes,
            text.len(),
            false,
        )
        .await?;
        self.sender
            .send(QueuedClientFrame::new(
                ConnectionFrame::LocalWebSocketText(text),
                permits,
            ))
            .await
            .map_err(|_| kxed_runtime::presence::FrameSendError::Closed)
    }

    fn try_send_connection_frame(
        &self,
        frame: ConnectionFrame,
        permits: BytePermits,
    ) -> std::result::Result<(), kxed_runtime::presence::FrameSendError> {
        self.sender
            .try_send(QueuedClientFrame::new(frame, permits))
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => kxed_runtime::presence::FrameSendError::Full,
                mpsc::error::TrySendError::Closed(_) => {
                    kxed_runtime::presence::FrameSendError::Closed
                }
            })
    }
}

impl kxed_runtime::presence::FrameSink for ClientFrameSender {
    fn try_send(
        &self,
        frame: ClientFrame,
        wire_bytes: usize,
    ) -> std::result::Result<(), kxed_runtime::presence::FrameSendError> {
        if self.termination.is_requested() {
            return Err(kxed_runtime::presence::FrameSendError::Closed);
        }
        self.try_send_admitted(frame, wire_bytes)
    }

    fn is_closed(&self) -> bool {
        self.termination.is_requested() || self.sender.is_closed()
    }

    /// 单登录闸门抢占在役连接时只摘路由不够：socket 还在，客户端仍能继续收发。
    /// 请求 termination 才能让读写循环收口并真正关闭这条连接。
    fn close(&self) {
        self.termination.request();
    }

    fn close_with(&self, reason: kxed_core::CloseReason) {
        self.termination.request_with(reason);
    }
}

pub(crate) fn frame_send_reject(error: kxed_runtime::presence::FrameSendError) -> Reject {
    match error {
        kxed_runtime::presence::FrameSendError::Full => Reject::Busy,
        kxed_runtime::presence::FrameSendError::Closed => Reject::Closed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::{CallFailure, FailureClass};

    #[test]
    fn text_on_a_binary_writer_is_a_settled_invariant() {
        let frame = ConnectionFrame::LocalWebSocketText(Utf8Bytes::from_static("text"));
        let error = frame.into_binary_payload().unwrap_err();
        assert_eq!(error.class(), FailureClass::Settled);
        assert!(error.may_have_executed());
    }
}
