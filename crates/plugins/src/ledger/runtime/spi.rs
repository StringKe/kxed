//! 账本分片归属放置 SPI：与底层集群传输解耦，只暴露业务归属语义与单调 Fencing 令牌。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;

/// 当前进程对某个账本分片（`group_id`）的归属判定结果。
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum LedgerOwnership {
    /// 本进程持有该分片写权，并分配了单调递增的 `fence` 令牌。
    Owned { fence: u64 },
    /// 该分片当前归属集群内其他节点，本进程应拒绝写入或由上层转发。
    Foreign,
    /// 集群拓扑尚未达成一致或法定人数不足，按 fail-closed 拒绝服务。
    Unavailable,
}

/// 分片归属放置 SPI，由宿主（如 `kxed` 的 Fabric HRW）或单机默认实现提供。
pub trait LedgerPlacement: Send + Sync {
    /// 查询本进程对指定 `group_id` 的实时归属与 Fencing 令牌。
    fn ownership(&self, group_id: &str) -> LedgerOwnership;
}

/// 单机默认放置实现：始终判定本进程拥有写权，并为每个分片单调分配正整数 `fence`。
#[derive(Debug)]
pub struct LocalLedgerPlacement {
    next_fence: AtomicU64,
    group_fences: Mutex<HashMap<String, u64>>,
}

impl Default for LocalLedgerPlacement {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalLedgerPlacement {
    /// 创建单机默认放置器，初始 `fence` 从 1 开始递增。
    pub fn new() -> Self {
        Self {
            next_fence: AtomicU64::new(1),
            group_fences: Mutex::new(HashMap::new()),
        }
    }

    /// 显式推进某个分片的 `fence`，供重启或故障注入场景模拟主权切换。
    pub fn bump_fence(&self, group_id: &str) -> u64 {
        let fence = self.next_fence.fetch_add(1, Ordering::AcqRel);
        self.group_fences.lock().insert(group_id.to_owned(), fence);
        fence
    }
}

impl LedgerPlacement for LocalLedgerPlacement {
    fn ownership(&self, group_id: &str) -> LedgerOwnership {
        let mut guard = self.group_fences.lock();
        let fence = *guard
            .entry(group_id.to_owned())
            .or_insert_with(|| self.next_fence.fetch_add(1, Ordering::AcqRel));
        LedgerOwnership::Owned { fence }
    }
}

/// 宿主通过 `AppState` 反向注入给 [`crate::ledger::LedgerPlugin`] 的放置适配器包装句柄。
#[derive(Clone)]
pub struct InstalledLedgerPlacement {
    inner: Arc<dyn LedgerPlacement>,
}

impl std::fmt::Debug for InstalledLedgerPlacement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InstalledLedgerPlacement").finish()
    }
}

impl InstalledLedgerPlacement {
    /// 封装宿主提供的 [`LedgerPlacement`] 实现。
    pub fn new(inner: Arc<dyn LedgerPlacement>) -> Self {
        Self { inner }
    }

    /// 取出内部的 [`LedgerPlacement`] 共享引用。
    pub fn into_inner(self) -> Arc<dyn LedgerPlacement> {
        self.inner
    }

    /// 克隆内部的 [`LedgerPlacement`] 共享引用。
    pub fn placement(&self) -> Arc<dyn LedgerPlacement> {
        Arc::clone(&self.inner)
    }
}
