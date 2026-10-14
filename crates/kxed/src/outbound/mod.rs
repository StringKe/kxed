pub(crate) mod datagram;
mod receiver;
mod stall;

pub(crate) use receiver::ClientFrameReceiver;
pub(crate) use stall::render_outbound_metrics;
#[cfg(test)]
pub(crate) use stall::OUTBOUND_STALL_LIMIT;

use crate::connection::ConnectionTermination;
use crate::AppErr;
use axum::extract::ws::Utf8Bytes;
use bytes::Bytes;
use kxed_fabric::Reject;
use kxed_presence::{ClientFrame, FrameRetentionLease, CONNECTION_OUTBOUND_CAPACITY};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::time::Instant;

pub(crate) const CONNECTION_OUTBOUND_BYTE_CAPACITY: usize = 1024 * 1024;
pub(crate) const PROCESS_OUTBOUND_BYTE_CAPACITY: usize = 64 * 1024 * 1024;
/// 进程预算余量低于保留区即进入紧张状态；推导见 docs/DESIGN.md 的出站公平份额一节。
pub(crate) const PROCESS_OUTBOUND_RESERVE: usize = PROCESS_OUTBOUND_BYTE_CAPACITY / 4;
pub(crate) const CONNECTION_OUTBOUND_FAIR_SHARE: usize = 256 * 1024;
const PROCESS_BUDGET_RETRY: std::time::Duration = std::time::Duration::from_millis(5);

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
        // 进程预算不排队：排队的 acquire 会把其他连接陆续释放的许可先划给自己，期间所有 try_send 都拿不到。
        let process = loop {
            match process.clone().try_acquire_many_owned(bytes) {
                Ok(permit) => break permit,
                Err(tokio::sync::TryAcquireError::Closed) => {
                    return Err(kxed_presence::FrameSendError::Closed)
                }
                Err(tokio::sync::TryAcquireError::NoPermits) => {
                    tokio::time::sleep(PROCESS_BUDGET_RETRY).await
                }
            }
        };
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
            Self::LocalWebSocketText(_) => Err(AppErr::internal(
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

    /// 进程预算紧张时，积压已达公平份额的连接不再入队，保留区只给积压少的连接：
    /// 否则几十条读速刚好避开驱逐的连接就能各占满 1MiB，让其余连接全部 Busy。
    fn admit_fair_share(&self) -> std::result::Result<(), kxed_presence::FrameSendError> {
        let retained =
            CONNECTION_OUTBOUND_BYTE_CAPACITY - self.connection_bytes.available_permits();
        if retained >= CONNECTION_OUTBOUND_FAIR_SHARE
            && self.process_bytes.available_permits() < PROCESS_OUTBOUND_RESERVE
        {
            return Err(kxed_presence::FrameSendError::Full);
        }
        Ok(())
    }

    pub(crate) fn try_send_admitted(
        &self,
        frame: ClientFrame,
        wire_bytes: usize,
    ) -> std::result::Result<(), kxed_presence::FrameSendError> {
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
    ) -> std::result::Result<(), kxed_presence::FrameSendError> {
        self.admit_fair_share()?;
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

    /// 等连接与进程预算各留出 `bytes` 字节、队列留出一项，调用方随后同步入队，帧可以在入队前一刻才生成。
    /// 至多等 `OUTBOUND_STALL_LIMIT`，超时是 `Full`；连接被要求关闭时立即返回 `Closed`。
    pub(crate) async fn reserve_local_websocket(
        &self,
        bytes: usize,
    ) -> std::result::Result<ReservedText, kxed_presence::FrameSendError> {
        let mut terminated = self.termination.subscribe();
        let reserve = async {
            let permits =
                BytePermits::reserve_wait(&self.connection_bytes, &self.process_bytes, bytes)
                    .await?;
            let slot = self
                .sender
                .clone()
                .reserve_owned()
                .await
                .map_err(|_| kxed_presence::FrameSendError::Closed)?;
            Ok::<_, kxed_presence::FrameSendError>(ReservedText { slot, permits })
        };
        tokio::select! {
            reserved = tokio::time::timeout(stall::OUTBOUND_STALL_LIMIT, reserve) => {
                reserved.unwrap_or(Err(kxed_presence::FrameSendError::Full))
            }
            _ = terminated.wait_for(|requested| *requested) => {
                Err(kxed_presence::FrameSendError::Closed)
            }
        }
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

/// `reserve_local_websocket` 留出的预算与队列项，`send` 时同步入队。
pub(crate) struct ReservedText {
    slot: mpsc::OwnedPermit<QueuedClientFrame>,
    permits: BytePermits,
}

impl ReservedText {
    pub(crate) fn send(self, text: Utf8Bytes) {
        let frame = ConnectionFrame::LocalWebSocketText(text);
        drop(self.slot.send(QueuedClientFrame::new(frame, self.permits)));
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

    fn close_with(&self, reason: kxed_core::CloseReason) {
        self.termination.request_with(reason);
    }
}

pub(crate) fn frame_send_reject(error: kxed_presence::FrameSendError) -> Reject {
    match error {
        kxed_presence::FrameSendError::Full => Reject::Busy,
        kxed_presence::FrameSendError::Closed => Reject::Closed,
    }
}
