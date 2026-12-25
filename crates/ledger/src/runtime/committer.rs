//! 分片攒批落盘提交器：按批次大小与等待窗口合并多个 `CommittedBatch` 并统一唤醒等待方。

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until};

use crate::core::{Account, CommittedBatch, RefundDelta};
use crate::metrics::{record_batch_committed, record_commit_failure};
use crate::store::{CommitReceipt, LedgerStore, StoreError};

use super::events::{
    LedgerBatchCommittedEvent, LedgerDomainEvent, LedgerEventSink, NoopLedgerEventSink,
    dispatch_event,
};

enum CommitterMsg {
    Commit {
        batch: CommittedBatch,
        reply: oneshot::Sender<Result<CommitReceipt, StoreError>>,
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
        let capacity = batch_size.max(1).saturating_mul(8).max(64);
        let (tx, rx) = mpsc::channel(capacity);
        let worker_poisoned = Arc::clone(&poisoned);
        let handle = tokio::spawn(run_committer(
            group_id,
            fence,
            initial_commit_seq,
            batch_size.max(1),
            batch_wait,
            store,
            worker_poisoned,
            event_sink,
            rx,
        ));
        Self {
            tx: Mutex::new(Some(tx)),
            poisoned,
            task: tokio::sync::Mutex::new(Some(handle)),
        }
    }

    /// 投递一个待落盘增量批次，返回持久化回执的异步接收端。
    pub async fn submit(
        &self,
        batch: CommittedBatch,
    ) -> Result<oneshot::Receiver<Result<CommitReceipt, StoreError>>, StoreError> {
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
            .send(CommitterMsg::Commit {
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

    /// 关闭入口并等待所有在途批次完成落盘，确保优雅停机零丢账。
    pub async fn drain(&self) {
        self.tx.lock().take();
        if let Some(handle) = self.task.lock().await.take() {
            let _ = handle.await;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_committer(
    group_id: String,
    fence: u64,
    mut last_commit_seq: u64,
    batch_size: usize,
    batch_wait: Duration,
    store: Arc<dyn LedgerStore>,
    poisoned: Arc<AtomicBool>,
    event_sink: Arc<dyn LedgerEventSink>,
    mut rx: mpsc::Receiver<CommitterMsg>,
) {
    while let Some(first) = rx.recv().await {
        let mut items = Vec::with_capacity(batch_size);
        let mut flushes = Vec::new();
        match first {
            CommitterMsg::Commit { batch, reply } => items.push((batch, reply)),
            CommitterMsg::Flush { reply } => flushes.push(reply),
        }

        if !items.is_empty()
            && flushes.is_empty()
            && items.len() < batch_size
            && !batch_wait.is_zero()
        {
            let deadline = Instant::now() + batch_wait;
            while items.len() < batch_size {
                match rx.try_recv() {
                    Ok(CommitterMsg::Commit { batch, reply }) => items.push((batch, reply)),
                    Ok(CommitterMsg::Flush { reply }) => {
                        flushes.push(reply);
                        break;
                    }
                    Err(mpsc::error::TryRecvError::Empty) => {
                        tokio::select! {
                            biased;
                            msg = rx.recv() => match msg {
                                Some(CommitterMsg::Commit { batch, reply }) => items.push((batch, reply)),
                                Some(CommitterMsg::Flush { reply }) => {
                                    flushes.push(reply);
                                    break;
                                }
                                None => break,
                            },
                            () = sleep_until(deadline) => break,
                        }
                    }
                    Err(mpsc::error::TryRecvError::Disconnected) => break,
                }
            }
        } else {
            while items.len() < batch_size {
                match rx.try_recv() {
                    Ok(CommitterMsg::Commit { batch, reply }) => items.push((batch, reply)),
                    Ok(CommitterMsg::Flush { reply }) => {
                        flushes.push(reply);
                        break;
                    }
                    Err(_) => break,
                }
            }
        }

        if !items.is_empty() {
            let item_count = items.len();
            let merged = merge_committed_batches(&items);
            match store.commit_batch(&group_id, fence, &merged).await {
                Ok(receipt) => {
                    last_commit_seq = receipt.commit_seq;
                    record_batch_committed(item_count);
                    dispatch_event(
                        event_sink.as_ref(),
                        LedgerDomainEvent::BatchCommitted(LedgerBatchCommittedEvent {
                            group_id: group_id.clone(),
                            commit_seq: receipt.commit_seq,
                            fence,
                            timestamp_ms: merged.timestamp_ms,
                            accounts_count: merged.accounts.len(),
                            committed_transfer_ids: receipt.committed_transfer_ids.clone(),
                            tombstones_count: merged.tombstones.len(),
                            refund_deltas_count: merged.refund_deltas.len(),
                            resolved_pendings_count: merged.resolved_pendings.len(),
                        }),
                    );
                    for (_, reply) in items {
                        let _ = reply.send(Ok(receipt.clone()));
                    }
                }
                Err(err) => {
                    // 落盘结果不确定或 Fencing 已过期：立刻毒化分片并拒绝所有待决写入，迫使上层驱逐重建。
                    record_commit_failure();
                    poisoned.store(true, Ordering::Release);
                    for (_, reply) in items {
                        let _ = reply.send(Err(err.clone()));
                    }
                    for flush in flushes {
                        let _ = flush.send(Err(err.clone()));
                    }
                    drain_pending_with_error(&mut rx, &err);
                    return;
                }
            }
        }

        for flush in flushes {
            let _ = flush.send(Ok(last_commit_seq));
        }
    }
}

fn drain_pending_with_error(rx: &mut mpsc::Receiver<CommitterMsg>, err: &StoreError) {
    rx.close();
    while let Ok(msg) = rx.try_recv() {
        match msg {
            CommitterMsg::Commit { reply, .. } => {
                let _ = reply.send(Err(err.clone()));
            }
            CommitterMsg::Flush { reply } => {
                let _ = reply.send(Err(err.clone()));
            }
        }
    }
}

fn merge_committed_batches(
    items: &[(
        CommittedBatch,
        oneshot::Sender<Result<CommitReceipt, StoreError>>,
    )],
) -> CommittedBatch {
    let mut merged = CommittedBatch::default();
    let mut accounts: BTreeMap<u128, Account> = BTreeMap::new();
    let mut refunds: BTreeMap<u128, u128> = BTreeMap::new();

    for (batch, _) in items {
        merged.timestamp_ms = merged.timestamp_ms.max(batch.timestamp_ms);
        for acc in &batch.accounts {
            accounts.insert(acc.id, *acc);
        }
        merged.transfers.extend_from_slice(&batch.transfers);
        merged.tombstones.extend_from_slice(&batch.tombstones);
        for delta in &batch.refund_deltas {
            let entry = refunds.entry(delta.original_transfer_id).or_insert(0);
            if delta.refunded_total > *entry {
                *entry = delta.refunded_total;
            }
        }
        merged
            .resolved_pendings
            .extend_from_slice(&batch.resolved_pendings);
    }

    merged.accounts = accounts.into_values().collect();
    merged.refund_deltas = refunds
        .into_iter()
        .map(|(original_transfer_id, refunded_total)| RefundDelta {
            original_transfer_id,
            refunded_total,
        })
        .collect();
    merged
}
