use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::sync::mpsc;

use crate::core::{Account, CreateAccountResult, CreateTransferResult, LedgerEngine, Transfer};
use crate::metrics::record_cold_load;
use crate::store::{GroupSnapshot, LedgerStore};

use super::super::committer::GroupCommitter;
use super::super::error::LedgerError;
use super::super::events::{
    dispatch_event, LedgerDomainEvent, LedgerEventSink, LedgerSnapshotSavedEvent,
};
use super::super::recovery::{
    map_store_err, now_epoch_ms, preload_cold_dependencies, retry_cold_transfers, CommitWait,
};
use super::ShardCommand;

pub(super) struct ShardActor {
    pub(super) group_id: String,
    pub(super) fence: u64,
    pub(super) engine: LedgerEngine,
    pub(super) store: Arc<dyn LedgerStore>,
    pub(super) committer: GroupCommitter,
    pub(super) hot_window_limit: usize,
    pub(super) poisoned: Arc<AtomicBool>,
    pub(super) event_sink: Arc<dyn LedgerEventSink>,
}

impl ShardActor {
    pub(super) async fn run(mut self, mut rx: mpsc::Receiver<ShardCommand>) {
        while let Some(cmd) = rx.recv().await {
            if self.poisoned.load(Ordering::Acquire) {
                self.reject_poisoned(cmd);
                break;
            }
            match cmd {
                ShardCommand::CreateAccounts { accounts, reply } => {
                    let _ = reply.send(self.handle_create_accounts(&accounts).await);
                }
                ShardCommand::CreateTransfers { transfers, reply } => {
                    let _ = reply.send(self.handle_create_transfers(&transfers).await);
                }
                ShardCommand::GetAccount { account_id, reply } => {
                    let _ = reply.send(self.handle_get_account(account_id).await);
                }
                ShardCommand::TrialBalance { ledger, reply } => {
                    let _ = reply.send(Ok(self.engine.trial_balance(ledger)));
                }
                ShardCommand::SaveSnapshot { reply } => {
                    let _ = reply.send(self.handle_save_snapshot().await);
                }
                ShardCommand::EvictHotTransfer { transfer_id, reply } => {
                    let removed = self
                        .engine
                        .evict_transfer_from_hot_window(transfer_id)
                        .is_some();
                    let _ = reply.send(removed);
                }
                ShardCommand::Drain { reply } => {
                    self.committer.drain().await;
                    let _ = reply.send(());
                    return;
                }
            }
        }
        self.committer.drain().await;
    }

    fn reject_poisoned(&self, cmd: ShardCommand) {
        let err = LedgerError::Indeterminate {
            group_id: self.group_id.clone(),
            reason: "shard poisoned after storage commit error".to_owned(),
        };
        match cmd {
            ShardCommand::CreateAccounts { reply, .. } => {
                let _ = reply.send(Err(err));
            }
            ShardCommand::CreateTransfers { reply, .. } => {
                let _ = reply.send(Err(err));
            }
            ShardCommand::GetAccount { reply, .. } => {
                let _ = reply.send(Err(err));
            }
            ShardCommand::TrialBalance { reply, .. } => {
                let _ = reply.send(Err(err));
            }
            ShardCommand::SaveSnapshot { reply } => {
                let _ = reply.send(Err(err));
            }
            ShardCommand::EvictHotTransfer { reply, .. } => {
                let _ = reply.send(false);
            }
            ShardCommand::Drain { reply } => {
                let _ = reply.send(());
            }
        }
    }

    async fn handle_create_accounts(
        &mut self,
        accounts: &[Account],
    ) -> Result<(Vec<CreateAccountResult>, CommitWait), LedgerError> {
        let (results, committed) = self.engine.create_accounts(accounts, now_epoch_ms());
        let rx = if committed.is_empty() {
            None
        } else {
            Some(
                self.committer
                    .submit(committed)
                    .await
                    .map_err(|e| map_store_err(&self.group_id, e))?,
            )
        };
        Ok((results, CommitWait { rx }))
    }

    async fn handle_create_transfers(
        &mut self,
        transfers: &[Transfer],
    ) -> Result<(Vec<CreateTransferResult>, CommitWait), LedgerError> {
        preload_cold_dependencies(&mut self.engine, &self.store, &self.group_id, transfers).await?;
        let now_ms = now_epoch_ms();
        let (mut results, mut committed) = self.engine.create_transfers(transfers, now_ms);
        retry_cold_transfers(
            &mut self.engine,
            &self.store,
            &self.group_id,
            transfers,
            now_ms,
            &mut results,
            &mut committed,
        )
        .await?;

        if self.hot_window_limit > 0 {
            self.engine.trim_hot_window(self.hot_window_limit);
        }
        let rx = if committed.is_empty() {
            None
        } else {
            Some(
                self.committer
                    .submit(committed)
                    .await
                    .map_err(|e| map_store_err(&self.group_id, e))?,
            )
        };
        Ok((results, CommitWait { rx }))
    }

    async fn handle_get_account(
        &mut self,
        account_id: u128,
    ) -> Result<Option<Account>, LedgerError> {
        if let Some(acc) = self.engine.account(account_id) {
            return Ok(Some(*acc));
        }
        record_cold_load("account");
        let loaded = self
            .store
            .load_account(&self.group_id, account_id)
            .await
            .map_err(|e| map_store_err(&self.group_id, e))?;
        if let Some(acc) = loaded {
            self.engine.inject_cold_account(acc);
        }
        Ok(loaded)
    }

    async fn handle_save_snapshot(&mut self) -> Result<GroupSnapshot, LedgerError> {
        let commit_seq = self
            .committer
            .flush()
            .await
            .map_err(|e| map_store_err(&self.group_id, e))?;
        let (accounts, transfers, tombstones, refunded_totals) = self.engine.snapshot_parts();
        let snapshot = GroupSnapshot {
            group_id: self.group_id.clone(),
            commit_seq,
            timestamp_ms: now_epoch_ms(),
            accounts,
            transfers,
            tombstones,
            refunded_totals,
        };
        self.store
            .save_snapshot(&self.group_id, self.fence, &snapshot)
            .await
            .map_err(|e| map_store_err(&self.group_id, e))?;
        dispatch_event(
            self.event_sink.as_ref(),
            LedgerDomainEvent::SnapshotSaved(LedgerSnapshotSavedEvent {
                group_id: self.group_id.clone(),
                commit_seq: snapshot.commit_seq,
                fence: self.fence,
                timestamp_ms: snapshot.timestamp_ms,
                accounts_count: snapshot.accounts.len(),
                transfers_count: snapshot.transfers.len(),
            }),
        );
        Ok(snapshot)
    }
}
