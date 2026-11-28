use crate::outbound::{frame_send_reject, BytePermits, CONNECTION_OUTBOUND_BYTE_CAPACITY};
use bytes::Bytes;
use kxed_runtime::fabric::Reject;
use kxed_runtime::presence::{ClientFrame, CONNECTION_OUTBOUND_CAPACITY};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;

pub(crate) struct QueuedDatagram {
    pub(crate) src: SocketAddr,
    pub(crate) bytes: Bytes,
    pub(crate) _permits: BytePermits,
}

#[derive(Clone)]
pub(crate) struct DatagramSender {
    sender: mpsc::Sender<QueuedDatagram>,
    direct_bytes: Arc<tokio::sync::Semaphore>,
    process_bytes: Arc<tokio::sync::Semaphore>,
}

impl DatagramSender {
    pub(crate) fn channel(process_bytes: Arc<tokio::sync::Semaphore>) -> (Self, DatagramReceiver) {
        let (sender, receiver) = mpsc::channel(CONNECTION_OUTBOUND_CAPACITY);
        (
            Self {
                sender,
                direct_bytes: Arc::new(tokio::sync::Semaphore::new(
                    CONNECTION_OUTBOUND_BYTE_CAPACITY,
                )),
                process_bytes,
            },
            DatagramReceiver { receiver },
        )
    }

    fn connection_budget() -> Arc<tokio::sync::Semaphore> {
        Arc::new(tokio::sync::Semaphore::new(
            CONNECTION_OUTBOUND_BYTE_CAPACITY,
        ))
    }

    pub(crate) fn try_send(
        &self,
        src: SocketAddr,
        bytes: Bytes,
    ) -> std::result::Result<(), Reject> {
        self.try_send_with_budget(src, bytes, &self.direct_bytes)
            .map_err(frame_send_reject)
    }

    fn try_send_with_budget(
        &self,
        src: SocketAddr,
        bytes: Bytes,
        connection_bytes: &Arc<tokio::sync::Semaphore>,
    ) -> std::result::Result<(), kxed_runtime::presence::FrameSendError> {
        if self.sender.is_closed() {
            return Err(kxed_runtime::presence::FrameSendError::Closed);
        }
        let permits = BytePermits::reserve(connection_bytes, &self.process_bytes, bytes.len())?;
        self.try_enqueue(src, bytes, permits)
    }

    fn try_send_frame(
        &self,
        src: SocketAddr,
        frame: ClientFrame,
        wire_bytes: usize,
        connection_bytes: &Arc<tokio::sync::Semaphore>,
    ) -> std::result::Result<(), kxed_runtime::presence::FrameSendError> {
        if self.sender.is_closed() {
            return Err(kxed_runtime::presence::FrameSendError::Closed);
        }
        let permits =
            BytePermits::reserve_frame(connection_bytes, &self.process_bytes, &frame, wire_bytes)?;
        let bytes = match frame {
            ClientFrame::Event { body, .. } | ClientFrame::Bytes(body) => body,
        };
        debug_assert_eq!(wire_bytes, bytes.len());
        self.try_enqueue(src, bytes, permits)
    }

    fn try_enqueue(
        &self,
        src: SocketAddr,
        bytes: Bytes,
        permits: BytePermits,
    ) -> std::result::Result<(), kxed_runtime::presence::FrameSendError> {
        self.sender
            .try_send(QueuedDatagram {
                src,
                bytes,
                _permits: permits,
            })
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => kxed_runtime::presence::FrameSendError::Full,
                mpsc::error::TrySendError::Closed(_) => {
                    kxed_runtime::presence::FrameSendError::Closed
                }
            })
    }
}

pub(crate) struct DatagramReceiver {
    pub(crate) receiver: mpsc::Receiver<QueuedDatagram>,
}

impl DatagramReceiver {
    pub(crate) async fn recv(&mut self) -> Option<QueuedDatagram> {
        self.receiver.recv().await
    }
}

#[derive(Clone)]
pub(crate) struct UdpFrameSink {
    src: SocketAddr,
    outbound: Arc<DatagramSender>,
    connection_bytes: Arc<tokio::sync::Semaphore>,
    terminated: Arc<AtomicBool>,
}

impl UdpFrameSink {
    pub(crate) fn new(src: SocketAddr, outbound: Arc<DatagramSender>) -> Self {
        Self {
            src,
            outbound,
            connection_bytes: DatagramSender::connection_budget(),
            terminated: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn termination(&self) -> Arc<AtomicBool> {
        self.terminated.clone()
    }
}

impl kxed_runtime::presence::FrameSink for UdpFrameSink {
    fn try_send(
        &self,
        frame: ClientFrame,
        wire_bytes: usize,
    ) -> std::result::Result<(), kxed_runtime::presence::FrameSendError> {
        if self.terminated.load(Ordering::Acquire) {
            return Err(kxed_runtime::presence::FrameSendError::Closed);
        }
        self.outbound
            .try_send_frame(self.src, frame, wire_bytes, &self.connection_bytes)
    }

    fn is_closed(&self) -> bool {
        self.terminated.load(Ordering::Acquire) || self.outbound.sender.is_closed()
    }

    /// UDP binding 没有可关闭的 socket：被单登录闸门抢占后必须自己拒绝后续帧，否则先前 binding 会一直借着同一个 writer 继续向客户端发送。
    fn close(&self) {
        self.terminated.store(true, Ordering::Release);
    }
}
