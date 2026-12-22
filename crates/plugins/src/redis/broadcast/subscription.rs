//! 广播订阅句柄：支持类型化与原始字节消费、优雅关闭及本地缓冲溢出/断线重连事件感知。

use super::envelope::SenderId;
use super::stop::StopMonitor;
use super::types::{BroadcastError, BroadcastEvent, RawBroadcastItem, ReadyState};
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::future::Future;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};
use tokio::sync::{broadcast, watch};

pub(super) struct LocalSubscriber {
    pub(super) id: u64,
    pub(super) skip_self: bool,
    pub(super) owner_sender: SenderId,
    pub(super) tx: broadcast::Sender<RawBroadcastItem>,
}

pub(super) type LocalTopicMap = Arc<Mutex<HashMap<String, Vec<LocalSubscriber>>>>;

pub(super) struct LocalCleanup {
    pub(super) topics: LocalTopicMap,
    pub(super) channel: String,
    pub(super) sub_id: u64,
}

impl LocalCleanup {
    fn remove(&self) {
        let mut guard = self.topics.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entries) = guard.get_mut(&self.channel) {
            entries.retain(|entry| entry.id != self.sub_id);
            if entries.is_empty() {
                guard.remove(&self.channel);
            }
        }
    }
}

/// 原始字节广播订阅句柄；析构或调用 [`Self::close`] 会立即终止后台订阅并回收连接。
pub struct RawBroadcastSubscription {
    channel: String,
    distributed: bool,
    rx: broadcast::Receiver<RawBroadcastItem>,
    ready: watch::Receiver<ReadyState>,
    stop: StopMonitor,
    local_stop: watch::Sender<bool>,
    local_cleanup: Option<LocalCleanup>,
    closed: bool,
}

impl RawBroadcastSubscription {
    pub(super) fn new(
        channel: String,
        distributed: bool,
        rx: broadcast::Receiver<RawBroadcastItem>,
        ready: watch::Receiver<ReadyState>,
        stop: StopMonitor,
        local_stop: watch::Sender<bool>,
        local_cleanup: Option<LocalCleanup>,
    ) -> Self {
        Self {
            channel,
            distributed,
            rx,
            ready,
            stop,
            local_stop,
            local_cleanup,
            closed: false,
        }
    }

    pub(super) fn closed(channel: String, distributed: bool) -> Self {
        let (_tx, rx) = broadcast::channel(1);
        let (_ready_tx, ready) = watch::channel(ReadyState::Closed);
        let (local_stop, local_rx) = watch::channel(true);
        let stop = StopMonitor::new(local_rx, None, None, None);
        Self {
            channel,
            distributed,
            rx,
            ready,
            stop,
            local_stop,
            local_cleanup: None,
            closed: true,
        }
    }

    /// 订阅的规范频道名（`kxed:broadcast:{slug}:{topic}`）。
    pub fn channel(&self) -> &str {
        &self.channel
    }

    /// 是否走 Redis 跨进程 Pub/Sub（`false` 表示无 Redis 时的进程内降级订阅）。
    pub fn is_distributed(&self) -> bool {
        self.distributed
    }

    /// 订阅是否已关闭或已收到取消信号。
    pub fn is_closed(&self) -> bool {
        self.closed || self.stop.is_cancelled()
    }

    /// 等待订阅就绪（本地模式立即返回 `true`；Redis 模式在首次 `SUBSCRIBE`/`SSUBSCRIBE` 成功后返回 `true`，取消或关闭时返回 `false`）。
    pub async fn wait_ready(&self) -> bool {
        if self.is_closed() {
            return false;
        }
        let mut ready = self.ready.clone();
        if *ready.borrow() != ReadyState::Pending {
            return *ready.borrow() == ReadyState::Ready;
        }
        tokio::select! {
            biased;
            () = self.stop.cancelled() => false,
            result = ready.wait_for(|state| *state != ReadyState::Pending) => {
                result.is_ok_and(|state| *state == ReadyState::Ready)
            }
        }
    }

    /// 接收下一条广播事件；通道关闭或停机信号触发时返回 `None`。
    pub async fn recv(&mut self) -> Option<BroadcastEvent<Vec<u8>>> {
        if self.closed {
            return None;
        }
        tokio::select! {
            biased;
            () = self.stop.cancelled() => {
                self.close();
                None
            }
            received = self.rx.recv() => match received {
                Ok(RawBroadcastItem::Message(bytes)) => {
                    Some(BroadcastEvent::Message(bytes.to_vec()))
                }
                Ok(RawBroadcastItem::Lagged(skipped)) => {
                    Some(BroadcastEvent::Lagged(skipped))
                }
                Ok(RawBroadcastItem::Reconnected) => {
                    Some(BroadcastEvent::Reconnected)
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    Some(BroadcastEvent::Lagged(skipped))
                }
                Err(broadcast::error::RecvError::Closed) => {
                    self.close();
                    None
                }
            }
        }
    }

    /// 接收下一条广播事件，并在给定外部取消 future（如 `CancellationToken::cancelled()`）触发时立即返回 `None`。
    pub async fn recv_until<F>(&mut self, cancel: F) -> Option<BroadcastEvent<Vec<u8>>>
    where
        F: Future,
    {
        tokio::select! {
            biased;
            _ = cancel => None,
            event = self.recv() => event,
        }
    }

    /// 主动关闭订阅并释放底层连接或本地通道槽位。
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        let _ = self.local_stop.send(true);
        if let Some(cleanup) = self.local_cleanup.take() {
            cleanup.remove();
        }
    }
}

impl Drop for RawBroadcastSubscription {
    fn drop(&mut self) {
        self.close();
    }
}

/// 类型化 JSON 广播订阅句柄；析构或调用 [`Self::close`] 会立即终止后台订阅并回收连接。
pub struct BroadcastSubscription<T> {
    raw: RawBroadcastSubscription,
    _marker: PhantomData<fn() -> T>,
}

impl<T> BroadcastSubscription<T> {
    pub(super) fn from_raw(raw: RawBroadcastSubscription) -> Self {
        Self {
            raw,
            _marker: PhantomData,
        }
    }

    /// 订阅的规范频道名（`kxed:broadcast:{slug}:{topic}`）。
    pub fn channel(&self) -> &str {
        self.raw.channel()
    }

    /// 是否走 Redis 跨进程 Pub/Sub（`false` 表示无 Redis 时的进程内降级订阅）。
    pub fn is_distributed(&self) -> bool {
        self.raw.is_distributed()
    }

    /// 订阅是否已关闭或已收到取消信号。
    pub fn is_closed(&self) -> bool {
        self.raw.is_closed()
    }

    /// 等待订阅就绪（本地模式立即返回 `true`；Redis 模式在首次订阅成功后返回 `true`）。
    pub async fn wait_ready(&self) -> bool {
        self.raw.wait_ready().await
    }

    /// 主动关闭订阅并释放底层连接或本地通道槽位。
    pub fn close(&mut self) {
        self.raw.close();
    }

    /// 转为原始字节订阅句柄。
    pub fn into_raw(self) -> RawBroadcastSubscription {
        self.raw
    }
}

impl<T: DeserializeOwned> BroadcastSubscription<T> {
    /// 接收并反序列化下一条广播事件；反序列化失败返回 `Some(Err(BroadcastError::Decode(_)))` 且不中断后续接收。
    pub async fn recv(&mut self) -> Option<Result<BroadcastEvent<T>, BroadcastError>> {
        match self.raw.recv().await? {
            BroadcastEvent::Message(bytes) => Some(
                serde_json::from_slice::<T>(&bytes)
                    .map(BroadcastEvent::Message)
                    .map_err(BroadcastError::Decode),
            ),
            BroadcastEvent::Lagged(skipped) => Some(Ok(BroadcastEvent::Lagged(skipped))),
            BroadcastEvent::Reconnected => Some(Ok(BroadcastEvent::Reconnected)),
        }
    }

    /// 接收下一条广播事件，并在给定外部取消 future（如 `CancellationToken::cancelled()`）触发时立即返回 `None`。
    pub async fn recv_until<F>(
        &mut self,
        cancel: F,
    ) -> Option<Result<BroadcastEvent<T>, BroadcastError>>
    where
        F: Future,
    {
        tokio::select! {
            biased;
            _ = cancel => None,
            event = self.recv() => event,
        }
    }
}
