//! 攒批提交后台工作循环：合并窗口内增量批次、落盘回执广播与失败毒化唤醒。

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep_until};

use crate::core::{Account, CommittedBatch, RefundDelta};
use crate::metrics::{record_batch_committed, record_commit_failure};
use crate::store::{CommitReceipt, LedgerStore, StoreError};

use super::super::events::{
    LedgerBatchCommittedEvent, LedgerDomainEvent, LedgerEventSink, dispatch_event,
};
use super::{CommitAck, CommitterMsg};

type CommitItem = (
    u64,
    CommittedBatch,
    watch::Sender<Option<Result<CommitReceipt, StoreError>>>,
);

fn push_msg(
    msg: CommitterMsg,
    items: &mut Vec<CommitItem>,
    flushes: &mut Vec<oneshot::Sender<Result<u64, StoreError>>>,
) -> bool {
    match msg {
        CommitterMsg::Commit {
            batch_id,
            batch,
            reply,
        } => {
            items.push((batch_id, batch, reply));
            false
        }
        CommitterMsg::Flush { reply } => {
            flushes.push(reply);
            true
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_committer(
    group_id: String,
    fence: u64,
    mut last_commit_seq: u64,
    batch_size: usize,
    batch_wait: Duration,
    store: Arc<dyn LedgerStore>,
    poisoned: Arc<AtomicBool>,
    event_sink: Arc<dyn LedgerEventSink>,
    ack_tx: Option<mpsc::UnboundedSender<CommitAck>>,
    mut rx: mpsc::Receiver<CommitterMsg>,
) {
    while let Some(first) = rx.recv().await {
        let mut items = Vec::with_capacity(batch_size);
        let mut flushes = Vec::new();
        let saw_flush = push_msg(first, &mut items, &mut flushes);

        if !items.is_empty() && !saw_flush && items.len() < batch_size && !batch_wait.is_zero() {
            let deadline = Instant::now() + batch_wait;
            while items.len() < batch_size {
                match rx.try_recv() {
                    Ok(msg) => {
                        if push_msg(msg, &mut items, &mut flushes) {
                            break;
                        }
                    }
                    Err(mpsc::error::TryRecvError::Empty) => {
                        tokio::select! {
                            biased;
                            msg = rx.recv() => match msg {
                                Some(m) => {
                                    if push_msg(m, &mut items, &mut flushes) {
                                        break;
                                    }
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
                    Ok(msg) => {
                        if push_msg(msg, &mut items, &mut flushes) {
                            break;
                        }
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
                    // 先入队分片已确认回执，再唤醒调用方，保证写后立读即可见已确认状态。
                    if let Some(ack) = &ack_tx {
                        for (batch_id, _, _) in &items {
                            let _ = ack.send((*batch_id, Ok(receipt.clone())));
                        }
                    }
                    for (_, _, reply) in items {
                        let _ = reply.send(Some(Ok(receipt.clone())));
                    }
                }
                Err(err) => {
                    // 落盘结果不确定或 Fencing 已过期：立刻毒化分片并唤醒全部待决等待者，迫使上层驱逐重建。
                    record_commit_failure();
                    poisoned.store(true, Ordering::Release);
                    if let Some(ack) = &ack_tx {
                        for (batch_id, _, _) in &items {
                            let _ = ack.send((*batch_id, Err(err.clone())));
                        }
                    }
                    for (_, _, reply) in items {
                        let _ = reply.send(Some(Err(err.clone())));
                    }
                    for flush in flushes {
                        let _ = flush.send(Err(err.clone()));
                    }
                    drain_pending_with_error(&mut rx, ack_tx.as_ref(), &err);
                    return;
                }
            }
        }

        for flush in flushes {
            let _ = flush.send(Ok(last_commit_seq));
        }
    }
}

fn drain_pending_with_error(
    rx: &mut mpsc::Receiver<CommitterMsg>,
    ack_tx: Option<&mpsc::UnboundedSender<CommitAck>>,
    err: &StoreError,
) {
    rx.close();
    while let Ok(msg) = rx.try_recv() {
        match msg {
            CommitterMsg::Commit {
                batch_id, reply, ..
            } => {
                if let Some(ack) = ack_tx {
                    let _ = ack.send((batch_id, Err(err.clone())));
                }
                let _ = reply.send(Some(Err(err.clone())));
            }
            CommitterMsg::Flush { reply } => {
                let _ = reply.send(Err(err.clone()));
            }
        }
    }
}

fn merge_committed_batches(items: &[CommitItem]) -> CommittedBatch {
    let mut merged = CommittedBatch::default();
    let mut accounts: BTreeMap<u128, Account> = BTreeMap::new();
    let mut refunds: BTreeMap<u128, u128> = BTreeMap::new();

    for (_, batch, _) in items {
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
