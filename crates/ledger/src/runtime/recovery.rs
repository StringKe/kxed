//! 分片状态机恢复重放、冷数据回查、批次追加、存储错误映射与策略适配器。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::core::{
    Account, CommittedBatch, LedgerConfig as EngineConfig, LedgerEngine, LedgerPolicy, Transfer,
    TransferFlags,
};
use crate::metrics::record_cold_load;
use crate::store::{GroupState, LedgerStore, StoreError};

use super::committer::CommitOutcomeRx;
use super::error::LedgerError;

pub(super) struct SharedPolicy(pub(super) Arc<dyn LedgerPolicy>);

impl LedgerPolicy for SharedPolicy {
    fn validate_transfer(
        &self,
        transfer: &Transfer,
        debit: &Account,
        credit: &Account,
    ) -> Result<(), u16> {
        self.0.validate_transfer(transfer, debit, credit)
    }
}

pub(super) struct CommitWait {
    pub(super) rx: Option<CommitOutcomeRx>,
}

pub(super) fn rebuild_engine(
    state: &GroupState,
    max_linked_chain: usize,
    policy: Arc<dyn LedgerPolicy>,
) -> LedgerEngine {
    let mut engine = LedgerEngine::with_config(EngineConfig {
        max_linked_chain,
        cold_store_backed: true,
    })
    .with_policy(SharedPolicy(policy));

    if let Some(snapshot) = &state.snapshot {
        for acc in &snapshot.accounts {
            engine.inject_cold_account(*acc);
        }
        let refunds: HashMap<u128, u128> = snapshot
            .refunded_totals
            .iter()
            .map(|r| (r.original_transfer_id, r.refunded_total))
            .collect();
        for tx in &snapshot.transfers {
            let refunded = refunds.get(&tx.transfer.id).copied().unwrap_or(0);
            engine.inject_cold_transfer(*tx, refunded);
        }
        for tomb in &snapshot.tombstones {
            engine.inject_tombstone(*tomb);
        }
    }

    for ev in &state.tail_events {
        engine.replay_committed_batch(&ev.batch);
    }
    engine
}

/// 在执行转账前按 Single-Flight 去重预加载热窗口缺失的账户与关联历史单据。
pub(super) async fn preload_cold_dependencies(
    pending_engine: &mut LedgerEngine,
    committed_engine: &mut LedgerEngine,
    store: &Arc<dyn LedgerStore>,
    group_id: &str,
    transfers: &[Transfer],
) -> Result<(), LedgerError> {
    let mut missing_accounts = HashSet::new();
    let mut missing_transfers = HashSet::new();

    for tx in transfers {
        if tx.debit_account_id != 0 && pending_engine.account(tx.debit_account_id).is_none() {
            missing_accounts.insert(tx.debit_account_id);
        }
        if tx.credit_account_id != 0 && pending_engine.account(tx.credit_account_id).is_none() {
            missing_accounts.insert(tx.credit_account_id);
        }
        if tx.id != 0
            && pending_engine.transfer(tx.id).is_none()
            && !pending_engine.has_tombstone(tx.id)
        {
            missing_transfers.insert(tx.id);
        }
        let references_prior = tx.flags.contains(TransferFlags::POST_PENDING)
            || tx.flags.contains(TransferFlags::VOID_PENDING)
            || tx.flags.contains(TransferFlags::REFUND)
            || tx.flags.contains(TransferFlags::VOID_OR_TOMBSTONE);
        if references_prior
            && tx.pending_id != 0
            && pending_engine.transfer(tx.pending_id).is_none()
        {
            missing_transfers.insert(tx.pending_id);
        }
    }

    for acc_id in missing_accounts {
        record_cold_load("account");
        if let Some(acc) = store
            .load_account(group_id, acc_id)
            .await
            .map_err(|err| map_store_err(group_id, err))?
        {
            pending_engine.inject_cold_account(acc);
            if committed_engine.account(acc.id).is_none() {
                committed_engine.inject_cold_account(acc);
            }
        }
    }

    load_cold_transfers(
        pending_engine,
        Some(committed_engine),
        store,
        group_id,
        &missing_transfers,
    )
    .await
}

pub(super) async fn load_cold_transfers(
    engine: &mut LedgerEngine,
    mut committed_engine: Option<&mut LedgerEngine>,
    store: &Arc<dyn LedgerStore>,
    group_id: &str,
    ids: &HashSet<u128>,
) -> Result<(), LedgerError> {
    for &transfer_id in ids {
        record_cold_load("transfer");
        let lookup = store
            .load_transfer(group_id, transfer_id)
            .await
            .map_err(|err| map_store_err(group_id, err))?;
        if let Some(tomb) = lookup.tombstone {
            engine.inject_tombstone(tomb);
            if let Some(committed) = committed_engine.as_deref_mut() {
                committed.inject_tombstone(tomb);
            }
        }
        if let Some(mut stored) = lookup.transfer {
            if let Some(pending_state) = lookup.pending_state {
                stored.pending_state = pending_state;
            }
            engine.inject_cold_transfer(stored, lookup.refunded_amount);
            if let Some(committed) = committed_engine.as_deref_mut()
                && committed.transfer(stored.transfer.id).is_none()
            {
                committed.inject_cold_transfer(stored, lookup.refunded_amount);
            }
        } else {
            engine.mark_cold_transfer_absent(transfer_id);
            if let Some(committed) = committed_engine.as_deref_mut() {
                committed.mark_cold_transfer_absent(transfer_id);
            }
        }
    }
    Ok(())
}

/// 若批次执行后仍有动态引用的冷单未命中热窗口，按 Single-Flight 去重回查并仅整链重跑包含 `NeedColdLoad` 的原子链。
#[allow(clippy::too_many_arguments)]
pub(super) async fn retry_cold_transfers(
    engine: &mut LedgerEngine,
    committed_engine: Option<&mut LedgerEngine>,
    store: &Arc<dyn LedgerStore>,
    group_id: &str,
    transfers: &[Transfer],
    now_ms: u64,
    results: &mut [crate::core::CreateTransferResult],
    committed: &mut CommittedBatch,
) -> Result<(), LedgerError> {
    use crate::core::CreateTransferResult;

    let missing: HashSet<u128> = results
        .iter()
        .filter_map(|res| match res {
            CreateTransferResult::NeedColdLoad(id) => Some(*id),
            _ => None,
        })
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    load_cold_transfers(engine, committed_engine, store, group_id, &missing).await?;

    // 按 LINKED 链边界切分，严禁跨链捞取其他已失败链的 LinkedEventFailed 残片。
    let mut start = 0;
    while start < transfers.len() {
        let mut end = start;
        while end < transfers.len() {
            let linked = transfers[end].flags.contains(TransferFlags::LINKED);
            end += 1;
            if !linked {
                break;
            }
        }
        let chain_needs_retry = results[start..end]
            .iter()
            .any(|res| matches!(res, CreateTransferResult::NeedColdLoad(_)));
        if chain_needs_retry {
            let (retry_results, retry_committed) =
                engine.create_transfers(&transfers[start..end], now_ms);
            results[start..end].copy_from_slice(&retry_results);
            append_batch(committed, retry_committed);
        }
        start = end;
    }
    Ok(())
}

pub(super) fn append_batch(target: &mut CommittedBatch, extra: CommittedBatch) {
    target.timestamp_ms = target.timestamp_ms.max(extra.timestamp_ms);
    target.accounts.extend(extra.accounts);
    target.transfers.extend(extra.transfers);
    target.tombstones.extend(extra.tombstones);
    target.refund_deltas.extend(extra.refund_deltas);
    target.resolved_pendings.extend(extra.resolved_pendings);
}

pub(super) async fn await_commit(group_id: &str, wait: CommitWait) -> Result<(), LedgerError> {
    let Some(mut rx) = wait.rx else {
        return Ok(());
    };
    loop {
        if let Some(outcome) = rx.borrow().clone() {
            return outcome
                .map(|_| ())
                .map_err(|err| map_store_err(group_id, err));
        }
        if rx.changed().await.is_err() {
            return Err(LedgerError::Indeterminate {
                group_id: group_id.to_owned(),
                reason: "committer dropped before acknowledging batch".to_owned(),
            });
        }
    }
}

pub(super) fn map_store_err(group_id: &str, err: StoreError) -> LedgerError {
    match err {
        StoreError::FenceStale { expected, actual } => LedgerError::FenceStale {
            group_id: group_id.to_owned(),
            expected,
            actual,
        },
        StoreError::Io(reason) | StoreError::Unavailable(reason) => LedgerError::Indeterminate {
            group_id: group_id.to_owned(),
            reason,
        },
        other => LedgerError::Store(other),
    }
}

pub(super) fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{AccountFlags, CreateTransferResult};
    use crate::store::MemoryLedgerStore;

    #[tokio::test]
    async fn retry_cold_transfers_isolates_failed_linked_chain() {
        let store: Arc<dyn LedgerStore> = Arc::new(MemoryLedgerStore::new());
        store.claim_group("g1", 1).await.expect("claim");
        let mut engine = LedgerEngine::with_config(EngineConfig {
            max_linked_chain: 64,
            cold_store_backed: true,
        });
        let (_, acc_batch) = engine.create_accounts(
            &[
                Account::new(1, 1, 100, AccountFlags::NONE),
                Account::new(2, 1, 101, AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS),
                Account::new(3, 1, 102, AccountFlags::NONE),
            ],
            100,
        );
        store.commit_batch("g1", 1, &acc_batch).await.unwrap();
        let (_, seed_batch) = engine.create_transfers(
            &[
                Transfer::new(10, 1, 2, 100, 1, 1, TransferFlags::NONE),
                Transfer::new(11, 2, 3, 50, 1, 1, TransferFlags::NONE),
            ],
            101,
        );
        store.commit_batch("g1", 1, &seed_batch).await.unwrap();
        assert!(engine.evict_transfer_from_hot_window(11).is_some());

        // 不走 preload，直接触发链 A 失败与链 B NeedColdLoad(11) 共存。
        let tx0 = Transfer::new(20, 2, 3, 10, 1, 1, TransferFlags::LINKED);
        let tx1 = Transfer::new(21, 2, 3, 999, 1, 1, TransferFlags::NONE);
        let tx2 = Transfer::new(22, 1, 2, 5, 1, 1, TransferFlags::LINKED);
        let mut tx3 = Transfer::new(23, 3, 2, 20, 1, 2, TransferFlags::REFUND);
        tx3.pending_id = 11;
        let batch = [tx0, tx1, tx2, tx3];

        let (mut results, mut committed) = engine.create_transfers(&batch, 102);
        assert_eq!(
            results,
            vec![
                CreateTransferResult::LinkedEventFailed,
                CreateTransferResult::ExceedsCredits,
                CreateTransferResult::LinkedEventFailed,
                CreateTransferResult::NeedColdLoad(11),
            ]
        );
        retry_cold_transfers(
            &mut engine,
            None,
            &store,
            "g1",
            &batch,
            102,
            &mut results,
            &mut committed,
        )
        .await
        .expect("retry");
        assert_eq!(
            results,
            vec![
                CreateTransferResult::LinkedEventFailed,
                CreateTransferResult::ExceedsCredits,
                CreateTransferResult::Ok {
                    effective_amount: 5
                },
                CreateTransferResult::Ok {
                    effective_amount: 20
                },
            ]
        );
        assert_eq!(engine.account(3).expect("acc3").credits_posted, 50);
        assert_eq!(engine.account(3).expect("acc3").debits_posted, 20);
    }
}
