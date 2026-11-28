//! 单分片状态机 Actor：冷启动重放、冷账户/冷单 Single-Flight 回查与落盘毒化保护。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::core::{
    Account, CreateAccountResult, CreateTransferResult, LedgerEngine, LedgerPolicy, Transfer,
    TrialBalance,
};
use crate::metrics::record_cold_load;
use crate::store::{GroupSnapshot, LedgerStore};

use super::committer::GroupCommitter;
use super::error::LedgerError;
use super::recovery::{
    await_commit, map_store_err, now_epoch_ms, preload_cold_dependencies, rebuild_engine,
    retry_cold_transfers, CommitWait,
};

pub(super) struct ShardOptions {
    pub(super) max_linked_chain: usize,
    pub(super) hot_window_limit: usize,
    pub(super) batch_size: usize,
    pub(super) batch_wait: Duration,
    pub(super) policy: Arc<dyn LedgerPolicy>,
}

enum ShardCommand {
    CreateAccounts {
        accounts: Vec<Account>,
        reply: oneshot::Sender<Result<(Vec<CreateAccountResult>, CommitWait), LedgerError>>,
    },
    CreateTransfers {
        transfers: Vec<Transfer>,
        reply: oneshot::Sender<Result<(Vec<CreateTransferResult>, CommitWait), LedgerError>>,
    },
    GetAccount {
        account_id: u128,
        reply: oneshot::Sender<Result<Option<Account>, LedgerError>>,
    },
    TrialBalance {
        ledger: u32,
        reply: oneshot::Sender<Result<TrialBalance, LedgerError>>,
    },
    SaveSnapshot {
        reply: oneshot::Sender<Result<GroupSnapshot, LedgerError>>,
    },
    EvictHotTransfer {
        transfer_id: u128,
        reply: oneshot::Sender<bool>,
    },
    Drain {
        reply: oneshot::Sender<()>,
    },
}

/// 供 [`super::LedgerService`] 持有的分片 Actor 句柄。
pub(super) struct ShardHandle {
    group_id: String,
    fence: u64,
    tx: mpsc::Sender<ShardCommand>,
    poisoned: Arc<AtomicBool>,
    task: tokio::sync::Mutex<Option<JoinHandle<()>>>,
}

impl ShardHandle {
    pub(super) async fn claim_and_spawn(
        group_id: String,
        fence: u64,
        store: Arc<dyn LedgerStore>,
        options: ShardOptions,
    ) -> Result<Self, LedgerError> {
        let state = store
            .claim_group(&group_id, fence)
            .await
            .map_err(|err| map_store_err(&group_id, err))?;
        let engine = rebuild_engine(&state, options.max_linked_chain, options.policy);
        let poisoned = Arc::new(AtomicBool::new(false));
        let committer = GroupCommitter::spawn(
            group_id.clone(),
            fence,
            state.commit_seq,
            options.batch_size,
            options.batch_wait,
            Arc::clone(&store),
            Arc::clone(&poisoned),
        );
        let (tx, rx) = mpsc::channel(options.batch_size.max(1).saturating_mul(8).max(64));
        let actor = ShardActor {
            group_id: group_id.clone(),
            fence,
            engine,
            store,
            committer,
            hot_window_limit: options.hot_window_limit,
            poisoned: Arc::clone(&poisoned),
        };
        let handle = tokio::spawn(actor.run(rx));
        Ok(Self {
            group_id,
            fence,
            tx,
            poisoned,
            task: tokio::sync::Mutex::new(Some(handle)),
        })
    }

    pub(super) fn fence(&self) -> u64 {
        self.fence
    }

    pub(super) fn is_poisoned(&self) -> bool {
        self.poisoned.load(Ordering::Acquire) || self.tx.is_closed()
    }

    async fn ask<R>(
        &self,
        build: impl FnOnce(oneshot::Sender<Result<R, LedgerError>>) -> ShardCommand,
    ) -> Result<R, LedgerError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(build(reply_tx))
            .await
            .map_err(|_| self.closed_err())?;
        reply_rx.await.map_err(|_| self.closed_err())?
    }

    pub(super) async fn create_accounts(
        &self,
        accounts: Vec<Account>,
    ) -> Result<Vec<CreateAccountResult>, LedgerError> {
        let (results, wait) = self
            .ask(|reply| ShardCommand::CreateAccounts { accounts, reply })
            .await?;
        await_commit(&self.group_id, wait).await?;
        Ok(results)
    }

    pub(super) async fn create_transfers(
        &self,
        transfers: Vec<Transfer>,
    ) -> Result<Vec<CreateTransferResult>, LedgerError> {
        let (results, wait) = self
            .ask(|reply| ShardCommand::CreateTransfers { transfers, reply })
            .await?;
        await_commit(&self.group_id, wait).await?;
        Ok(results)
    }

    pub(super) async fn account(&self, account_id: u128) -> Result<Option<Account>, LedgerError> {
        self.ask(|reply| ShardCommand::GetAccount { account_id, reply })
            .await
    }

    pub(super) async fn trial_balance(&self, ledger: u32) -> Result<TrialBalance, LedgerError> {
        self.ask(|reply| ShardCommand::TrialBalance { ledger, reply })
            .await
    }

    pub(super) async fn save_snapshot(&self) -> Result<GroupSnapshot, LedgerError> {
        self.ask(|reply| ShardCommand::SaveSnapshot { reply }).await
    }

    pub(super) async fn evict_hot_transfer(&self, transfer_id: u128) -> bool {
        let (reply, reply_rx) = oneshot::channel();
        if self
            .tx
            .send(ShardCommand::EvictHotTransfer { transfer_id, reply })
            .await
            .is_err()
        {
            return false;
        }
        reply_rx.await.unwrap_or(false)
    }

    pub(super) async fn drain(&self) {
        let (reply, reply_rx) = oneshot::channel();
        if self.tx.send(ShardCommand::Drain { reply }).await.is_ok() {
            let _ = reply_rx.await;
        }
        if let Some(handle) = self.task.lock().await.take() {
            let _ = handle.await;
        }
    }

    fn closed_err(&self) -> LedgerError {
        LedgerError::Indeterminate {
            group_id: self.group_id.clone(),
            reason: "shard actor terminated".to_owned(),
        }
    }
}

struct ShardActor {
    group_id: String,
    fence: u64,
    engine: LedgerEngine,
    store: Arc<dyn LedgerStore>,
    committer: GroupCommitter,
    hot_window_limit: usize,
    poisoned: Arc<AtomicBool>,
}

impl ShardActor {
    async fn run(mut self, mut rx: mpsc::Receiver<ShardCommand>) {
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
                    let removed = self.engine.evict_transfer_from_hot_window(transfer_id).is_some();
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
            ShardCommand::CreateAccounts { reply, .. } => { let _ = reply.send(Err(err)); }
            ShardCommand::CreateTransfers { reply, .. } => { let _ = reply.send(Err(err)); }
            ShardCommand::GetAccount { reply, .. } => { let _ = reply.send(Err(err)); }
            ShardCommand::TrialBalance { reply, .. } => { let _ = reply.send(Err(err)); }
            ShardCommand::SaveSnapshot { reply } => { let _ = reply.send(Err(err)); }
            ShardCommand::EvictHotTransfer { reply, .. } => { let _ = reply.send(false); }
            ShardCommand::Drain { reply } => { let _ = reply.send(()); }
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
            Some(self.committer.submit(committed).await.map_err(|e| map_store_err(&self.group_id, e))?)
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
        retry_cold_transfers(&mut self.engine, &self.store, &self.group_id, transfers, now_ms, &mut results, &mut committed).await?;

        if self.hot_window_limit > 0 {
            self.engine.trim_hot_window(self.hot_window_limit);
        }
        let rx = if committed.is_empty() {
            None
        } else {
            Some(self.committer.submit(committed).await.map_err(|e| map_store_err(&self.group_id, e))?)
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
        let loaded = self.store.load_account(&self.group_id, account_id).await.map_err(|e| map_store_err(&self.group_id, e))?;
        if let Some(acc) = loaded {
            self.engine.inject_cold_account(acc);
        }
        Ok(loaded)
    }

    async fn handle_save_snapshot(&mut self) -> Result<GroupSnapshot, LedgerError> {
        let commit_seq = self.committer.flush().await.map_err(|e| map_store_err(&self.group_id, e))?;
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
        self.store.save_snapshot(&self.group_id, self.fence, &snapshot).await.map_err(|e| map_store_err(&self.group_id, e))?;
        Ok(snapshot)
    }
}
