//! 分片攒批落盘提交器：按批次大小与等待窗口合并多个 `CommittedBatch` 并统一唤醒等待方。

mod worker;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::core::CommittedBatch;
use crate::store::{CommitReceipt, LedgerStore, StoreError};

use super::events::{LedgerEventSink, NoopLedgerEventSink};
use worker::run_committer;

/// 供原写入方与同批重复请求共享等待的持久化结果接收端。
pub type CommitOutcomeRx = watch::Receiver<Option<Result<CommitReceipt, StoreError>>>;
pub(super) type CommitAck = (u64, Result<CommitReceipt, StoreError>);

pub(super) enum CommitterMsg {
    Commit {
        batch_id: u64,
        batch: CommittedBatch,
        reply: watch::Sender<Option<Result<CommitReceipt, StoreError>>>,
    },
    Flush {
        reply: oneshot::Sender<Result<u64, StoreError>>,
    },
}

/// 单分片攒批提交器，负责将高频小批合并为单次 [`LedgerStore::commit_batch`] 并在优雅停机时完整排空。
pub struct GroupCommitter {
    tx: Mutex<Option<mpsc::Sender<CommitterMsg>>>,
    poisoned: Arc<AtomicBool>,
    task: tokio::sync::Mutex<Option<JoinHandle<()>>>,
}

impl GroupCommitter {
    /// 为指定分片启动后台攒批落盘任务。
    pub fn spawn(
        group_id: String,
        fence: u64,
        initial_commit_seq: u64,
        batch_size: usize,
        batch_wait: Duration,
        store: Arc<dyn LedgerStore>,
        poisoned: Arc<AtomicBool>,
    ) -> Self {
        Self::spawn_with_event_sink(
            group_id,
            fence,
            initial_commit_seq,
            batch_size,
            batch_wait,
            store,
            poisoned,
            Arc::new(NoopLedgerEventSink),
        )
    }

    /// 为指定分片启动带关键领域事件接收槽的后台攒批落盘任务。
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_with_event_sink(
        group_id: String,
        fence: u64,
        initial_commit_seq: u64,
        batch_size: usize,
        batch_wait: Duration,
        store: Arc<dyn LedgerStore>,
        poisoned: Arc<AtomicBool>,
        event_sink: Arc<dyn LedgerEventSink>,
    ) -> Self {
        Self::spawn_inner(
            group_id,
            fence,
            initial_commit_seq,
            batch_size,
            batch_wait,
            store,
            poisoned,
            event_sink,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn spawn_for_shard(
        group_id: String,
        fence: u64,
        initial_commit_seq: u64,
        batch_size: usize,
        batch_wait: Duration,
        store: Arc<dyn LedgerStore>,
        poisoned: Arc<AtomicBool>,
        event_sink: Arc<dyn LedgerEventSink>,
        ack_tx: mpsc::UnboundedSender<CommitAck>,
    ) -> Self {
        Self::spawn_inner(
            group_id,
            fence,
            initial_commit_seq,
            batch_size,
            batch_wait,
            store,
            poisoned,
            event_sink,
            Some(ack_tx),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_inner(
        group_id: String,
        fence: u64,
        initial_commit_seq: u64,
        batch_size: usize,
        batch_wait: Duration,
        store: Arc<dyn LedgerStore>,
        poisoned: Arc<AtomicBool>,
        event_sink: Arc<dyn LedgerEventSink>,
        ack_tx: Option<mpsc::UnboundedSender<CommitAck>>,
    ) -> Self {
        let capacity = batch_size.max(1).saturating_mul(8).max(64);
        let (tx, rx) = mpsc::channel(capacity);
        let handle = tokio::spawn(run_committer(
            group_id,
            fence,
            initial_commit_seq,
            batch_size.max(1),
            batch_wait,
            store,
            Arc::clone(&poisoned),
            event_sink,
            ack_tx,
            rx,
        ));
        Self {
            tx: Mutex::new(Some(tx)),
            poisoned,
            task: tokio::sync::Mutex::new(Some(handle)),
        }
    }

    /// 投递一个待落盘增量批次，返回可共享克隆的持久化回执异步接收端。
    pub async fn submit(
        &self,
        batch_id: u64,
        batch: CommittedBatch,
    ) -> Result<CommitOutcomeRx, StoreError> {
        if self.poisoned.load(Ordering::Acquire) {
            return Err(StoreError::Unavailable(
                "ledger committer poisoned; shard must rebuild".to_owned(),
            ));
        }
        let sender =
            self.tx.lock().as_ref().cloned().ok_or_else(|| {
                StoreError::Unavailable("ledger committer is draining".to_owned())
            })?;
        let (reply_tx, reply_rx) = watch::channel(None);
        sender
            .send(CommitterMsg::Commit {
                batch_id,
                batch,
                reply: reply_tx,
            })
            .await
            .map_err(|_| StoreError::Unavailable("ledger committer closed".to_owned()))?;
        Ok(reply_rx)
    }

    /// 等待此前全部已提交批次完成落盘，并返回当前已确认的最新 `commit_seq`。
    pub async fn flush(&self) -> Result<u64, StoreError> {
        if self.poisoned.load(Ordering::Acquire) {
            return Err(StoreError::Unavailable(
                "ledger committer poisoned; shard must rebuild".to_owned(),
            ));
        }
        let sender =
            self.tx.lock().as_ref().cloned().ok_or_else(|| {
                StoreError::Unavailable("ledger committer is draining".to_owned())
            })?;
        let (reply_tx, reply_rx) = oneshot::channel();
        sender
            .send(CommitterMsg::Flush { reply: reply_tx })
            .await
            .map_err(|_| StoreError::Unavailable("ledger committer closed".to_owned()))?;
        reply_rx.await.map_err(|_| {
            StoreError::Unavailable("ledger committer terminated during flush".to_owned())
        })?
    }

    /// 关闭入口并等待所有在途批次处理完；落盘失败经各批次的回执返回，本方法不报错。
    pub async fn drain(&self) {
        self.tx.lock().take();
        if let Some(handle) = self.task.lock().await.take() {
            let _ = handle.await;
        }
    }
}
