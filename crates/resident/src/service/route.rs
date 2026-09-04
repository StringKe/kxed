//! `route::<R>` 与接管门控入口：本机是否是某个 key 的 owner，不是则给出当
//! 前视图认为的 owner；冷激活的 reserve+spawn 与握手发起也在这里，因为它
//! 们只在 `route()` 判定本机是 owner 之后才会发生，是同一次判定的延伸。

use super::ResidentService;
use crate::actor::{self, ActorArgs};
use crate::contract::effective_idle_timeout;
use crate::error::ResidentError;
use crate::metrics::ActivateRejectReason;
use crate::placement::{claim, Locate};
use crate::table::{
    ClaimAdmission, ClaimStamp, ResidentHandle, ResidentKey, ResidentSlot, ResidentTable,
};
use crate::{Resident, ResidentId};
use kxed_fabric::NodeId;
use std::sync::Arc;
use tokio::sync::{mpsc, Notify};

/// `route::<R>` 的判定结果：本机是 owner 时直接给出可投递的句柄，否则给出
/// 当前视图认为的 owner（`kxed_fabric::NodeId` 只在 crate 内部流动，见
/// `.claude/rules` 对 `ResidentCtx`/`ResidentRef` 公开面的约束）。
pub(crate) enum RouteTarget {
    Local(ResidentHandle),
    Foreign(NodeId),
}

/// `route::<R>` 判定失败的原因；单独区分 `Bootstrapping`——放置视图还没算
/// 过第一次，调用方应等 `PlacementState::wait_primed` 而不是直接终局失败。
/// 不进公开签名，只在 `reference.rs` / `service/inbound.rs` 之间流动。
pub(crate) enum RouteError {
    Resident(ResidentError),
    Bootstrapping,
}

impl From<ResidentError> for RouteError {
    fn from(error: ResidentError) -> Self {
        Self::Resident(error)
    }
}

impl ResidentService {
    /// 放置判定是热路径唯一的正确性闸门：本机 `ResidentRef` 调用与远端入站
    /// 帧（`accept_call`）走同一个 `route`，「是不是 owner」与「不是的话谁
    /// 是」在同一次视图快照里一次性决定，不拆成两次独立读取。
    pub(crate) fn route<R: Resident>(&self, id: &ResidentId) -> Result<RouteTarget, RouteError> {
        if self.is_closed() {
            return Err(ResidentError::Closed.into());
        }
        let key = ResidentKey {
            kind: R::KIND,
            id: id.clone(),
        };
        let digest = ResidentTable::digest_of(R::NAMESPACE, id.as_str());
        let now = tokio::time::Instant::now();
        if let Some(handle) = self.table.get(&key, &digest) {
            return match self
                .placement
                .locate_existing(&digest, &handle.verified_epoch, now)
            {
                Locate::Local(_) => Ok(RouteTarget::Local(handle)),
                Locate::Foreign(node) => {
                    // 本机还留着一个已经不归自己的 slot。差分 sweep 是有界轮转，
                    // 可能还没轮到它；这里主动让出，否则它会与新 owner 上的实例
                    // 一起处于激活态，且 `deactivate` 迟迟不执行。
                    handle.relocate.notify_one();
                    Ok(RouteTarget::Foreign(node))
                }
                Locate::Degraded | Locate::LeaseExpired => Err(ResidentError::Unavailable.into()),
                Locate::Bootstrapping => Err(RouteError::Bootstrapping),
            };
        }
        let verified_epoch = match self.placement.locate_new(&digest, now) {
            Locate::Local(epoch) => epoch,
            Locate::Foreign(node) => return Ok(RouteTarget::Foreign(node)),
            Locate::Degraded => {
                self.metrics
                    .record_activate_reject(ActivateRejectReason::Degraded);
                return Err(ResidentError::Unavailable.into());
            }
            Locate::LeaseExpired => {
                return Err(ResidentError::Unavailable.into());
            }
            Locate::Bootstrapping => return Err(RouteError::Bootstrapping),
        };
        let claimed = self.admit_claim(&key, verified_epoch, now)?;
        let (instance, id_bytes) = match self.table.try_reserve(id.as_str().len()) {
            Ok(reserved) => reserved,
            Err(_exhausted) => {
                if claimed {
                    self.table.claim_finish(&key);
                }
                self.metrics
                    .record_activate_reject(ActivateRejectReason::Capacity);
                return Err(ResidentError::Busy.into());
            }
        };
        let fence = self.fence.next();
        let (inbox, receiver) = mpsc::channel(self.settings.capacity_mailbox);
        let shutdown = Arc::new(Notify::new());
        let relocate = Arc::new(Notify::new());
        let args = ActorArgs {
            id: id.clone(),
            fence,
            receiver,
            shutdown: shutdown.clone(),
            relocate: relocate.clone(),
            activate_timeout: self.settings.activate_timeout,
            call_timeout: self.settings.call_timeout,
            deactivate_timeout: self.settings.deactivate_timeout,
            idle_timeout: effective_idle_timeout::<R>(self.settings.idle_timeout),
            state: self.state.clone(),
            metrics: self.metrics.clone(),
            table: self.table.clone(),
            key: key.clone(),
            digest,
        };
        let handle = self.table.insert_if_absent(key.clone(), &digest, move || {
            actor::spawn::<R>(args);
            ResidentSlot::new(
                inbox,
                shutdown,
                relocate,
                fence,
                digest,
                verified_epoch,
                instance,
                id_bytes,
            )
        });
        if claimed {
            self.table.claim_finish(&key);
        }
        Ok(RouteTarget::Local(handle))
    }

    /// 接管门控入口（设计 §5.2）：只在「本机没有 slot 但 placement 判定本机是 owner」时调用。
    /// `Ok(_)` 才允许立即 reserve+spawn；`Started` 会 spawn 一个独立的后台任务，本次调用和其余分支一样立刻返回错误。
    /// 返回值表示本次调用是否在 ClaimSet 里留下了待撤销的占位。
    fn admit_claim(
        &self,
        key: &ResidentKey,
        epoch: u64,
        now: tokio::time::Instant,
    ) -> Result<bool, ResidentError> {
        if claim::can_skip_probe(&self.placement, &self.settings, now) {
            return Ok(false);
        }
        let stamp = ClaimStamp {
            epoch,
            lease_generation: self.placement.lease_generation(),
        };
        let ttl = claim::takeover_window(&self.settings);
        match self.table.claim_begin(key, stamp, now, ttl) {
            ClaimAdmission::Proceed => Ok(true),
            ClaimAdmission::Started => {
                self.spawn_claim_handshake(key.clone());
                Err(ResidentError::Unavailable)
            }
            ClaimAdmission::Pending => Err(ResidentError::Unavailable),
            ClaimAdmission::Full => {
                self.metrics
                    .record_activate_reject(ActivateRejectReason::Capacity);
                Err(ResidentError::Busy)
            }
        }
    }

    /// 唯一的握手发起点：只在 `admit_claim` 把这个 key 从「无记录」转成
    /// `InFlight` 的那一次调用触发，克隆出的资源与 `route()` 本身完全解
    /// 耦——即使这次调用的 `ResidentRef` 早已放弃等待，握手仍然独立完成。
    fn spawn_claim_handshake(&self, key: ResidentKey) {
        let Some(fabric) = self.fabric.clone() else {
            // `can_skip_probe` 在没有集群（未接 fabric）时恒为真，不会走
            // 到这里；防御性兜底，避免真的发生时把 key 卡死在 InFlight。
            self.table.claim_abandon(&key);
            return;
        };
        let placement = self.placement.clone();
        let table = self.table.clone();
        let fence = self.fence.clone();
        let settings = self.settings.clone();
        tokio::spawn(async move {
            claim::run_handshake(fabric, placement, table, fence, key, settings).await;
        });
    }
}
