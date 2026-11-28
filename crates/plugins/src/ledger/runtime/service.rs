//! 复式账本对外统一异步服务入口：按 `group_id` 路由到独立分片 Actor，并处理驱逐与优雅停机。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;

use crate::ledger::core::{
    Account, AllowAllPolicy, CreateAccountResult, CreateTransferResult, LedgerPolicy,
    SessionLedger, Transfer, TrialBalance,
};
use crate::ledger::metrics::record_shard_eviction;
use crate::ledger::store::{GroupSnapshot, LedgerCommitEvent, LedgerStore};

use super::error::LedgerError;
use super::recovery::map_store_err;
use super::shard::{ShardHandle, ShardOptions};
use super::spi::{LedgerOwnership, LedgerPlacement};

/// 账本运行时核心参数。
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct LedgerRuntimeConfig {
    pub batch_size: usize,
    pub batch_wait: Duration,
    pub hot_window_limit: usize,
    pub max_linked_chain: usize,
}

impl Default for LedgerRuntimeConfig {
    fn default() -> Self {
        Self {
            batch_size: 64,
            batch_wait: Duration::from_millis(2),
            hot_window_limit: 100_000,
            max_linked_chain: 64,
        }
    }
}

impl LedgerRuntimeConfig {
    pub(crate) const fn from_parts(
        batch_size: usize,
        batch_wait: Duration,
        hot_window_limit: usize,
        max_linked_chain: usize,
    ) -> Self {
        Self {
            batch_size,
            batch_wait,
            hot_window_limit,
            max_linked_chain,
        }
    }
}

/// 复式账本统一异步服务句柄，由 [`crate::ledger::LedgerPlugin`] 注入到 `AppState`。
#[derive(Clone)]
pub struct LedgerService {
    inner: Arc<ServiceInner>,
}

struct ServiceInner {
    store: Arc<dyn LedgerStore>,
    placement: Arc<dyn LedgerPlacement>,
    config: LedgerRuntimeConfig,
    policy: Arc<dyn LedgerPolicy>,
    shards: Mutex<HashMap<String, Arc<ShardHandle>>>,
    shutting_down: AtomicBool,
}

impl std::fmt::Debug for LedgerService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LedgerService")
            .field("config", &self.inner.config)
            .field(
                "shutting_down",
                &self.inner.shutting_down.load(Ordering::Relaxed),
            )
            .finish()
    }
}

impl LedgerService {
    /// 基于存储后端、归属放置器与运行时配置构造 [`LedgerService`]。
    pub fn new(
        store: Arc<dyn LedgerStore>,
        placement: Arc<dyn LedgerPlacement>,
        config: LedgerRuntimeConfig,
    ) -> Self {
        Self {
            inner: Arc::new(ServiceInner {
                store,
                placement,
                config,
                policy: Arc::new(AllowAllPolicy),
                shards: Mutex::new(HashMap::new()),
                shutting_down: AtomicBool::new(false),
            }),
        }
    }

    /// 绑定业务自定义同步账务策略（仅在服务启动前配置）。
    pub fn with_policy(self, policy: Arc<dyn LedgerPolicy>) -> Self {
        Self {
            inner: Arc::new(ServiceInner {
                store: Arc::clone(&self.inner.store),
                placement: Arc::clone(&self.inner.placement),
                config: self.inner.config,
                policy,
                shards: Mutex::new(HashMap::new()),
                shutting_down: AtomicBool::new(false),
            }),
        }
    }

    /// 在指定分片批量创建账户，保证落盘确认后返回。
    pub async fn create_accounts(
        &self,
        group_id: &str,
        accounts: Vec<Account>,
    ) -> Result<Vec<CreateAccountResult>, LedgerError> {
        let shard = self.ensure_shard(group_id).await?;
        let res = shard.create_accounts(accounts).await;
        self.evict_if_needed(group_id, &shard, &res).await;
        res
    }

    /// 在指定分片批量执行转账（支持 `LINKED` 原子链、两阶段预留、退款与防悬挂冲正）。
    pub async fn create_transfers(
        &self,
        group_id: &str,
        transfers: Vec<Transfer>,
    ) -> Result<Vec<CreateTransferResult>, LedgerError> {
        let shard = self.ensure_shard(group_id).await?;
        let res = shard.create_transfers(transfers).await;
        self.evict_if_needed(group_id, &shard, &res).await;
        res
    }

    /// 查询指定分片中的账户快照，热内存未命中时自动冷加载。
    pub async fn account(
        &self,
        group_id: &str,
        account_id: u128,
    ) -> Result<Option<Account>, LedgerError> {
        let shard = self.ensure_shard(group_id).await?;
        let res = shard.account(account_id).await;
        self.evict_if_needed(group_id, &shard, &res).await;
        res
    }

    /// 核验指定分片内某资产域的实时试算平衡。
    pub async fn trial_balance(
        &self,
        group_id: &str,
        ledger: u32,
    ) -> Result<TrialBalance, LedgerError> {
        let shard = self.ensure_shard(group_id).await?;
        let res = shard.trial_balance(ledger).await;
        self.evict_if_needed(group_id, &shard, &res).await;
        res
    }

    /// 按提交序号拉取分片事件流，供 Outbox 与对账消费。
    pub async fn events_since(
        &self,
        group_id: &str,
        after_seq: u64,
        limit: usize,
    ) -> Result<Vec<LedgerCommitEvent>, LedgerError> {
        self.inner
            .store
            .load_events_since(group_id, after_seq, limit)
            .await
            .map_err(|err| map_store_err(group_id, err))
    }

    /// 刷盘并生成指定分片的检查点快照，加速重启恢复并截断历史 WAL。
    pub async fn save_snapshot(&self, group_id: &str) -> Result<GroupSnapshot, LedgerError> {
        let shard = self.ensure_shard(group_id).await?;
        let res = shard.save_snapshot().await;
        self.evict_if_needed(group_id, &shard, &res).await;
        res
    }

    /// 创建用于高频房间或撮合会话的纯内存局内子账本。
    pub fn new_session(&self, session_id: u128, ledger: u32) -> SessionLedger {
        SessionLedger::new(session_id, ledger)
    }

    /// 手动淘汰指定分片热窗口中的单笔历史流水，供冷单回查运维或测试使用。
    pub async fn evict_hot_transfer(
        &self,
        group_id: &str,
        transfer_id: u128,
    ) -> Result<bool, LedgerError> {
        let shard = self.ensure_shard(group_id).await?;
        Ok(shard.evict_hot_transfer(transfer_id).await)
    }

    /// 排空全部活跃分片的在途攒批队列，确保优雅停机零丢账。
    pub async fn drain(&self) -> Result<(), LedgerError> {
        self.inner.shutting_down.store(true, Ordering::Release);
        let handles: Vec<Arc<ShardHandle>> = {
            let mut guard = self.inner.shards.lock().await;
            guard.drain().map(|(_, handle)| handle).collect()
        };
        for handle in handles {
            handle.drain().await;
        }
        Ok(())
    }

    /// 关闭服务并释放全部活跃分片 Actor。
    pub async fn shutdown(&self) -> Result<(), LedgerError> {
        self.drain().await
    }

    async fn ensure_shard(&self, group_id: &str) -> Result<Arc<ShardHandle>, LedgerError> {
        if self.inner.shutting_down.load(Ordering::Acquire) {
            return Err(LedgerError::Shutdown);
        }
        let fence = match self.inner.placement.ownership(group_id) {
            LedgerOwnership::Owned { fence } => fence,
            LedgerOwnership::Foreign => {
                self.evict_shard(group_id, "foreign").await;
                return Err(LedgerError::ForeignGroup {
                    group_id: group_id.to_owned(),
                });
            }
            LedgerOwnership::Unavailable => {
                self.evict_shard(group_id, "unavailable").await;
                return Err(LedgerError::PlacementUnavailable {
                    group_id: group_id.to_owned(),
                });
            }
        };

        loop {
            let mut guard = self.inner.shards.lock().await;
            if let Some(existing) = guard.get(group_id) {
                if !existing.is_poisoned() && existing.fence() == fence {
                    return Ok(Arc::clone(existing));
                }
                let reason = if existing.is_poisoned() {
                    "poisoned"
                } else {
                    "fence_changed"
                };
                if let Some(stale) = guard.remove(group_id) {
                    record_shard_eviction(reason);
                    drop(guard);
                    stale.drain().await;
                    // 释放锁排空旧分片期间可能有并发协程已新建同 fence 分片，必须重新获锁复查。
                    continue;
                }
            }

            let options = ShardOptions {
                max_linked_chain: self.inner.config.max_linked_chain,
                hot_window_limit: self.inner.config.hot_window_limit,
                batch_size: self.inner.config.batch_size,
                batch_wait: self.inner.config.batch_wait,
                policy: Arc::clone(&self.inner.policy),
            };
            let handle = Arc::new(
                ShardHandle::claim_and_spawn(
                    group_id.to_owned(),
                    fence,
                    Arc::clone(&self.inner.store),
                    options,
                )
                .await?,
            );
            guard.insert(group_id.to_owned(), Arc::clone(&handle));
            return Ok(handle);
        }
    }

    async fn evict_if_needed<T>(
        &self,
        group_id: &str,
        shard: &Arc<ShardHandle>,
        result: &Result<T, LedgerError>,
    ) {
        let should_evict = shard.is_poisoned()
            || matches!(
                result,
                Err(LedgerError::FenceStale { .. } | LedgerError::Indeterminate { .. })
            );
        if !should_evict {
            return;
        }
        let reason = match result {
            Err(LedgerError::FenceStale { .. }) => "fence_stale",
            Err(LedgerError::Indeterminate { .. }) => "indeterminate",
            _ => "poisoned",
        };
        let removed = {
            let mut guard = self.inner.shards.lock().await;
            if guard
                .get(group_id)
                .is_some_and(|cur| Arc::ptr_eq(cur, shard))
            {
                guard.remove(group_id)
            } else {
                None
            }
        };
        if let Some(stale) = removed {
            record_shard_eviction(reason);
            stale.drain().await;
        }
    }

    async fn evict_shard(&self, group_id: &str, reason: &'static str) {
        let removed = self.inner.shards.lock().await.remove(group_id);
        if let Some(stale) = removed {
            record_shard_eviction(reason);
            stale.drain().await;
        }
    }
}
