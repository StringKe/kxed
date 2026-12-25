use crate::mesh::codec::ENVELOPE_RESERVE_BYTES;
use crate::mesh::error::{MeshError, RemoteError};
use crate::mesh::protocol::{MeshFrame, decode_payload, encode_payload, ensure_frame_fits};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

/// 流内入站事件。
pub(crate) enum StreamEvent {
    Item(Vec<u8>),
    Closed(Option<RemoteError>),
    Cancelled,
}

/// 供会话读循环投递帧与补充信用的流控制句柄。
pub(crate) struct StreamEntry {
    pub(crate) inbound_tx: mpsc::Sender<StreamEvent>,
    pub(crate) outbound_credits: Arc<Semaphore>,
    pub(crate) cancel: CancellationToken,
}

struct StreamCleanup {
    stream_id: u64,
    frame_tx: mpsc::Sender<MeshFrame>,
    outbound_closed: Arc<AtomicBool>,
    on_drop: Option<Box<dyn FnOnce() + Send + Sync>>,
}

impl Drop for StreamCleanup {
    fn drop(&mut self) {
        if !self.outbound_closed.swap(true, Ordering::AcqRel) {
            let _ = self
                .frame_tx
                .try_send(MeshFrame::Cancel { id: self.stream_id });
        }
        if let Some(callback) = self.on_drop.take() {
            callback();
        }
    }
}

/// 双向实时流发送半部，受对端 `StreamCredit` 信用背压约束。
#[derive(Clone)]
pub struct MeshStreamSender {
    stream_id: u64,
    frame_tx: mpsc::Sender<MeshFrame>,
    outbound_credits: Arc<Semaphore>,
    outbound_closed: Arc<AtomicBool>,
    cancel: CancellationToken,
    max_frame_bytes: usize,
    _cleanup: Arc<StreamCleanup>,
}

/// 双向实时流接收半部，消费后按阈值自动回发 `StreamCredit`。
pub struct MeshStreamReceiver {
    stream_id: u64,
    frame_tx: mpsc::Sender<MeshFrame>,
    inbound_rx: mpsc::Receiver<StreamEvent>,
    consumed_since_grant: u32,
    refill_threshold: u32,
    cancel: CancellationToken,
    _cleanup: Arc<StreamCleanup>,
}

/// 对等双向实时流句柄，支持任意一端发送/接收多帧、信用背压与 drop 自动取消传播。
pub struct MeshStream {
    sender: MeshStreamSender,
    receiver: MeshStreamReceiver,
}

impl MeshStream {
    pub(crate) fn new(
        stream_id: u64,
        frame_tx: mpsc::Sender<MeshFrame>,
        initial_credits: u32,
        max_frame_bytes: usize,
        on_drop: Box<dyn FnOnce() + Send + Sync>,
    ) -> (Self, StreamEntry) {
        let capacity = (initial_credits as usize).saturating_add(4);
        let (inbound_tx, inbound_rx) = mpsc::channel(capacity);
        let outbound_credits = Arc::new(Semaphore::new(initial_credits as usize));
        let outbound_closed = Arc::new(AtomicBool::new(false));
        let cancel = CancellationToken::new();
        let cleanup = Arc::new(StreamCleanup {
            stream_id,
            frame_tx: frame_tx.clone(),
            outbound_closed: Arc::clone(&outbound_closed),
            on_drop: Some(on_drop),
        });
        let refill_threshold = (initial_credits / 2).max(1);
        let sender = MeshStreamSender {
            stream_id,
            frame_tx: frame_tx.clone(),
            outbound_credits: Arc::clone(&outbound_credits),
            outbound_closed,
            cancel: cancel.clone(),
            max_frame_bytes,
            _cleanup: Arc::clone(&cleanup),
        };
        let receiver = MeshStreamReceiver {
            stream_id,
            frame_tx,
            inbound_rx,
            consumed_since_grant: 0,
            refill_threshold,
            cancel: cancel.clone(),
            _cleanup: cleanup,
        };
        let entry = StreamEntry {
            inbound_tx,
            outbound_credits,
            cancel,
        };
        (Self { sender, receiver }, entry)
    }

    /// 返回当前流在多路复用连接上的 `stream_id`。
    pub fn stream_id(&self) -> u64 {
        self.sender.stream_id
    }

    /// `send_bytes` 单条消息可接受的最大字节数，调用方据此切块。
    pub fn max_item_bytes(&self) -> usize {
        self.sender.max_item_bytes()
    }

    /// 发送一条序列化后的流消息（受对端信用背压阻塞）。
    pub async fn send<T: Serialize>(&self, item: &T) -> Result<(), MeshError> {
        self.sender.send(item).await
    }

    /// 发送一条原始字节流消息（受对端信用背压阻塞）。
    pub async fn send_bytes(&self, data: Vec<u8>) -> Result<(), MeshError> {
        self.sender.send_bytes(data).await
    }

    /// 接收下一条反序列化后的流消息；对端正常关闭返回 `Ok(None)`。
    pub async fn recv<T: DeserializeOwned>(&mut self) -> Result<Option<T>, MeshError> {
        self.receiver.recv().await
    }

    /// 接收下一条原始字节流消息；对端正常关闭返回 `Ok(None)`。
    pub async fn recv_bytes(&mut self) -> Result<Option<Vec<u8>>, MeshError> {
        self.receiver.recv_bytes().await
    }

    /// 正常关闭本端发送方向（发送 `StreamClose` 帧）。
    pub fn close(&self) -> Result<(), MeshError> {
        self.sender.close()
    }

    /// 携带错误信息关闭本端发送方向。
    pub fn close_with_error(&self, reason: impl Into<String>) -> Result<(), MeshError> {
        self.sender.close_with_error(reason)
    }

    /// 返回当前流是否已被取消或关闭。
    pub fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }

    /// 拆分为独立的发送半部与接收半部，便于并发双向收发。
    pub fn split(self) -> (MeshStreamSender, MeshStreamReceiver) {
        (self.sender, self.receiver)
    }

    pub(crate) fn clone_sender(&self) -> MeshStreamSender {
        self.sender.clone()
    }
}

impl MeshStreamSender {
    pub(crate) fn close_with_remote_error(&self, err: RemoteError) {
        if !self.outbound_closed.swap(true, Ordering::AcqRel) {
            let _ = self.frame_tx.try_send(MeshFrame::StreamClose {
                id: self.stream_id,
                err: Some(err),
            });
        }
    }

    pub fn stream_id(&self) -> u64 {
        self.stream_id
    }

    pub fn is_closed(&self) -> bool {
        self.outbound_closed.load(Ordering::Acquire) || self.cancel.is_cancelled()
    }

    /// 与 `MeshStream::max_item_bytes` 相同。
    pub fn max_item_bytes(&self) -> usize {
        // 最坏开销：变体 tag 1 字节 + u64 varint id 10 字节 + 数据长度 varint + 封套预留。
        let len_varint = (usize::BITS - self.max_frame_bytes.leading_zeros()).div_ceil(7) as usize;
        self.max_frame_bytes
            .saturating_sub(1 + 10 + len_varint + ENVELOPE_RESERVE_BYTES)
    }

    pub async fn send<T: Serialize>(&self, item: &T) -> Result<(), MeshError> {
        let data = encode_payload(item)?;
        self.send_bytes(data).await
    }

    pub async fn send_bytes(&self, data: Vec<u8>) -> Result<(), MeshError> {
        if self.outbound_closed.load(Ordering::Acquire) {
            return Err(MeshError::StreamClosed {
                reason: "outbound stream already closed".to_owned(),
            });
        }
        let frame = MeshFrame::StreamItem {
            id: self.stream_id,
            data,
        };
        ensure_frame_fits(&frame, self.max_frame_bytes)?;
        let permit = tokio::select! {
            biased;
            () = self.cancel.cancelled() => {
                return Err(MeshError::StreamClosed {
                    reason: "stream cancelled by peer or transport".to_owned(),
                });
            }
            acquired = self.outbound_credits.acquire() => {
                acquired.map_err(|_| MeshError::StreamClosed {
                    reason: "stream credit semaphore closed".to_owned(),
                })?
            }
        };
        if self.outbound_closed.load(Ordering::Acquire) {
            return Err(MeshError::StreamClosed {
                reason: "outbound stream closed while waiting for credits".to_owned(),
            });
        }
        permit.forget();
        tokio::select! {
            biased;
            () = self.cancel.cancelled() => {
                Err(MeshError::StreamClosed {
                    reason: "stream cancelled by peer or transport".to_owned(),
                })
            }
            res = self.frame_tx.send(frame) => res.map_err(|_| MeshError::StreamClosed {
                reason: "mesh session writer closed".to_owned(),
            }),
        }
    }

    pub fn close(&self) -> Result<(), MeshError> {
        if !self.outbound_closed.swap(true, Ordering::AcqRel) {
            let _ = self.frame_tx.try_send(MeshFrame::StreamClose {
                id: self.stream_id,
                err: None,
            });
        }
        Ok(())
    }

    pub fn close_with_error(&self, reason: impl Into<String>) -> Result<(), MeshError> {
        if !self.outbound_closed.swap(true, Ordering::AcqRel) {
            let _ = self.frame_tx.try_send(MeshFrame::StreamClose {
                id: self.stream_id,
                err: Some(RemoteError {
                    code: "mesh_stream_closed".to_owned(),
                    status: 502,
                    message: reason.into(),
                    not_executed: false,
                }),
            });
        }
        Ok(())
    }
}

impl MeshStreamReceiver {
    pub fn stream_id(&self) -> u64 {
        self.stream_id
    }

    pub async fn recv<T: DeserializeOwned>(&mut self) -> Result<Option<T>, MeshError> {
        let Some(bytes) = self.recv_bytes().await? else {
            return Ok(None);
        };
        decode_payload(&bytes).map(Some)
    }

    pub async fn recv_bytes(&mut self) -> Result<Option<Vec<u8>>, MeshError> {
        match self.inbound_rx.recv().await {
            Some(StreamEvent::Item(data)) => {
                self.consumed_since_grant = self.consumed_since_grant.saturating_add(1);
                if self.consumed_since_grant >= self.refill_threshold {
                    let credits = self.consumed_since_grant;
                    self.consumed_since_grant = 0;
                    let _ = self.frame_tx.try_send(MeshFrame::StreamCredit {
                        id: self.stream_id,
                        credits,
                    });
                }
                Ok(Some(data))
            }
            Some(StreamEvent::Closed(None)) | None => Ok(None),
            Some(StreamEvent::Closed(Some(err))) => Err(MeshError::Remote {
                code: err.code,
                status: err.status,
                message: err.message,
            }),
            Some(StreamEvent::Cancelled) => {
                self.cancel.cancel();
                Err(MeshError::StreamClosed {
                    reason: "stream cancelled by peer".to_owned(),
                })
            }
        }
    }
}
