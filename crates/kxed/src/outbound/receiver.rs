#[cfg(test)]
use super::ConnectionFrame;
use super::stall::{self, OUTBOUND_STALL_LIMIT};
use super::{CONNECTION_OUTBOUND_BYTE_CAPACITY, CONNECTION_OUTBOUND_FAIR_SHARE, QueuedClientFrame};
use crate::server::wait_for_watch;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

pub(crate) struct ClientFrameReceiver {
    receiver: mpsc::Receiver<QueuedClientFrame>,
    connection_bytes: Arc<tokio::sync::Semaphore>,
    backlog_since: Option<Instant>,
    evicted: bool,
}

impl ClientFrameReceiver {
    pub(super) fn new(
        receiver: mpsc::Receiver<QueuedClientFrame>,
        connection_bytes: Arc<tokio::sync::Semaphore>,
    ) -> Self {
        Self {
            receiver,
            connection_bytes,
            backlog_since: None,
            evicted: false,
        }
    }

    /// 单次写期限管不到逐帧都能写完的慢读连接，它们会长期占住进程出站预算。
    /// 判为慢读后本接收端只返回 `None`，writer 收尾并由 owner 关闭连接；积压帧在此同步丢弃，许可不等 writer 写完 close 才归还。
    fn fresh(&mut self, queued: QueuedClientFrame) -> Option<QueuedClientFrame> {
        if self.evicted {
            return None;
        }
        if !self.is_slow_reader(&queued) {
            return Some(queued);
        }
        drop(queued);
        self.evicted = true;
        self.receiver.close();
        while let Ok(backlog) = self.receiver.try_recv() {
            drop(backlog);
        }
        stall::record_eviction();
        tracing::warn!(
            category = "overload",
            status = "evicted",
            handler = "writer",
            "outbound backlog outlived the stall limit; closing the connection"
        );
        None
    }

    /// 队首帧排队超时说明对端读得比积压慢；队首帧每次都在期限内取出、但积压持续高于公平份额的连接，读速只够维持积压，同样在长期占用进程预算。
    /// 队列排空或积压降到公平份额以下即重新计时。
    fn is_slow_reader(&mut self, queued: &QueuedClientFrame) -> bool {
        if queued.enqueued.elapsed() > OUTBOUND_STALL_LIMIT {
            return true;
        }
        let retained =
            CONNECTION_OUTBOUND_BYTE_CAPACITY - self.connection_bytes.available_permits();
        if self.receiver.is_empty() || retained < CONNECTION_OUTBOUND_FAIR_SHARE {
            self.backlog_since = None;
            return false;
        }
        self.backlog_since
            .get_or_insert_with(Instant::now)
            .elapsed()
            > OUTBOUND_STALL_LIMIT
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
    ) -> std::result::Result<kxed_runtime::presence::ClientFrame, mpsc::error::TryRecvError> {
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
    ) -> std::result::Result<kxed_core::http::ws::Utf8Bytes, mpsc::error::TryRecvError> {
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
