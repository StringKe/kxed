//! 单分片状态机 Actor：冷启动重放、冷账户/冷单 Single-Flight 回查与落盘毒化保护。

mod actor;
mod pending;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::core::{
    Account, CreateAccountResult, CreateTransferResult, LedgerPolicy, Transfer, TrialBalance,
};
use crate::store::{GroupSnapshot, LedgerStore};

use self::actor::ShardActor;
use self::pending::PendingLedgerTracker;
use super::committer::GroupCommitter;
use super::error::LedgerError;
use super::events::LedgerEventSink;
use super::recovery::{CommitWait, await_commit, map_store_err, rebuild_engine};

pub(super) struct ShardOptions {
    pub(super) max_linked_chain: usize,
    pub(super) hot_window_limit: usize,
    pub(super) batch_size: usize,
    pub(super) batch_wait: Duration,
    pub(super) policy: Arc<dyn LedgerPolicy>,
    pub(super) event_sink: Arc<dyn LedgerEventSink>,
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
        let committed_engine = rebuild_engine(
            &state,
            options.max_linked_chain,
            Arc::clone(&options.policy),
        );
        let pending_engine = rebuild_engine(&state, options.max_linked_chain, options.policy);
        let poisoned = Arc::new(AtomicBool::new(false));
        let (ack_tx, ack_rx) = mpsc::unbounded_channel();
        let committer = GroupCommitter::spawn_for_shard(
            group_id.clone(),
            fence,
            state.commit_seq,
            options.batch_size,
            options.batch_wait,
            Arc::clone(&store),
            Arc::clone(&poisoned),
            Arc::clone(&options.event_sink),
            ack_tx,
        );
        let (tx, rx) = mpsc::channel(options.batch_size.max(1).saturating_mul(8).max(64));
        let actor = ShardActor {
            group_id: group_id.clone(),
            fence,
            committed_engine,
            pending_engine,
            pending: PendingLedgerTracker::new(),
            ack_rx,
            store,
            committer,
            hot_window_limit: options.hot_window_limit,
            poisoned: Arc::clone(&poisoned),
            event_sink: options.event_sink,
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
