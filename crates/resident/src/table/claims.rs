//! 接管门控 in-flight 的 key 集合：`route()` 与 `placement/claim.rs` 之间唯一的
//! 共享状态，只回答「这个 key 现在能不能安全激活」，从不安装 slot。

use super::ResidentKey;
use parking_lot::RwLock;
use std::collections::HashMap;

/// 接管门控（`placement/claim.rs`）进行状态；只在 `Absent -> Claiming` 转
/// 换期间存在。`Cleared` 是握手完成到调用方真正 `insert_if_absent` 之间
/// 的短暂中间态：门控本身从不安装 slot，只负责「现在可以安全激活了」。
enum ClaimState {
    InFlight,
    /// 只对握手完成时的视图 epoch 有效：视图一变，前任集合就可能不同，
    /// 旧的 `Cleared` 不能再证明任何事。
    Cleared {
        epoch: u64,
    },
}

/// `route()` 调用 [`ClaimSet::begin`] 之后要做的事。
pub(crate) enum ClaimAdmission {
    /// 无需（或已经完成）握手，调用方直接继续 reserve+spawn。
    Proceed,
    /// 本次调用是这个 key 的握手发起者，需要自行 spawn 后台任务。
    Started,
    /// 已有握手在跑，调用方不重复发起，只需要返回可重试错误。
    Pending,
    /// 有界容量已满。
    Full,
}

/// 接管门控 in-flight 的 key 集合（设计 §5.2）：有界，防止大量互不相关的
/// 冷 key 同时触发探测把并发 ask 打爆；容量与实例上限同阶，因为每个成功
/// 的 claim 最终都会消耗恰好一个实例名额。
pub(super) struct ClaimSet {
    entries: RwLock<HashMap<ResidentKey, ClaimState>>,
    capacity: usize,
}

impl ClaimSet {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            entries: RwLock::new(HashMap::new()),
            capacity,
        }
    }

    pub(super) fn begin(&self, key: &ResidentKey, epoch: u64) -> ClaimAdmission {
        let mut entries = self.entries.write();
        match entries.get(key) {
            Some(ClaimState::Cleared { epoch: cleared }) if *cleared == epoch => {
                entries.remove(key);
                ClaimAdmission::Proceed
            }
            Some(ClaimState::InFlight) => ClaimAdmission::Pending,
            // 陈旧的 `Cleared` 与从未登记等价：原地改成新一轮 InFlight。
            Some(ClaimState::Cleared { .. }) => {
                entries.insert(key.clone(), ClaimState::InFlight);
                ClaimAdmission::Started
            }
            None => {
                if entries.len() >= self.capacity {
                    return ClaimAdmission::Full;
                }
                entries.insert(key.clone(), ClaimState::InFlight);
                ClaimAdmission::Started
            }
        }
    }

    pub(super) fn mark_cleared(&self, key: &ResidentKey, epoch: u64) {
        if let Some(state) = self.entries.write().get_mut(key) {
            *state = ClaimState::Cleared { epoch };
        }
    }

    pub(super) fn abandon(&self, key: &ResidentKey) {
        self.entries.write().remove(key);
    }
}
