//! `route::<R>` 与接管门控入口：本机是否是某个 key 的 owner，不是则给出当
//! 前视图认为的 owner；冷激活的 reserve+spawn 与握手发起也在这里，因为它
//! 们只在 `route()` 判定本机是 owner 之后才会发生，是同一次判定的延伸。

use super::ResidentService;
use crate::actor::{self, ActorArgs};
use crate::contract::effective_idle_timeout;
use crate::error::ResidentError;
use crate::metrics::{ActivateRejectReason, MailboxRejectReason};
use crate::ownership::{ActivationGuard, OwnershipGuard};
use crate::placement::{claim, Locate};
use crate::table::{
    ClaimAdmission, ClaimStamp, MailboxPermit, ResidentHandle, ResidentKey, ResidentSlot,
    ShutdownSignal,
};
use crate::{Resident, ResidentId};
use kxed_fabric::NodeId;
use std::sync::{Arc, OnceLock};
use tokio::sync::{mpsc, Notify};

/// `route::<R>` 的判定结果：本机是 owner 时直接给出可投递的句柄，否则给出
/// 当前视图认为的 owner（`kxed_fabric::NodeId` 只在 crate 内部流动，见
/// `.claude/rules` 对 `ResidentCtx`/`ResidentRef` 公开面的约束）。`Local` 同时带着这条消息的邮箱字节许可证。
pub(crate) enum RouteTarget {
    Local(ResidentHandle, MailboxPermit),
    Foreign(NodeId),
}

/// `route::<R>` 判定失败的原因；单独区分 `Bootstrapping`——放置视图还没算
/// 过第一次，调用方应等 `PlacementState::wait_primed` 而不是直接终局失败。
/// 不进公开签名，只在 `reference.rs` / `service/inbound.rs` 之间流动。
pub(crate) enum RouteError {
    Resident(ResidentError),
    /// 进程级邮箱字节预算耗尽。调用方同样得到 `Busy`，notify 侧计为 `mailbox` 丢弃而不是 `capacity`。
    MailboxBytes,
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
    pub(crate) fn route<R: Resident>(
        &self,
        id: &ResidentId,
        encoded_len: usize,
    ) -> Result<RouteTarget, RouteError> {
        if self.is_closed() {
            return Err(ResidentError::Closed.into());
        }
        let key = ResidentKey {
            kind: R::KIND,
            id: id.clone(),
        };
        let digest = id.digest::<R>();
        let now = tokio::time::Instant::now();
        if let Some(handle) = self.table.get(&key, &digest) {
            return match self
                .placement
                .locate_existing(&digest, &handle.verified_epoch, now)
            {
                Locate::Local(_) => {
                    let budget = self.reserve_mailbox::<R>(encoded_len)?;
                    Ok(RouteTarget::Local(handle, budget))
                }
                Locate::Foreign(node) => {
                    // 本机还留着一个已经不归自己的 slot。差分 sweep 是有界轮转，
                    // 可能还没轮到它；这里主动让出，否则它会与新 owner 上的实例
                    // 一起处于激活态，且 `deactivate` 迟迟不执行。
                    handle.yield_ownership();
                    Ok(RouteTarget::Foreign(node))
                }
                Locate::Degraded | Locate::LeaseExpired => Err(ResidentError::Unavailable.into()),
                Locate::Bootstrapping => Err(RouteError::Bootstrapping),
            };
        }
        // begin_drain 之后不再接纳新的冷激活：本进程正在退出，新装一个实体只
        // 会在几十毫秒后被自己停用，调用方拿到 `Unavailable` 才能换一个进程。
        if !self.is_admitting() {
            self.metrics
                .record_activate_reject(ActivateRejectReason::Draining);
            return Err(ResidentError::Unavailable.into());
        }
        // 代次先于租约校验取，区间取宽更保守：提交点比较的是「判定期间代次没
        // 变过」，多覆盖一点只会多拒绝，不会漏放。
        let generation = self.placement.lease_generation();
        let verified_epoch = match self.placement.locate_new(&digest, now) {
            Locate::Local(epoch) => epoch,
            Locate::Foreign(node) => return Ok(RouteTarget::Foreign(node)),
            Locate::Degraded => {
                self.metrics
                    .record_activate_reject(ActivateRejectReason::Degraded);
                return Err(ResidentError::Unavailable.into());
            }
            Locate::LeaseExpired => {
                self.metrics
                    .record_activate_reject(ActivateRejectReason::LeaseExpired);
                return Err(ResidentError::Unavailable.into());
            }
            Locate::Bootstrapping => return Err(RouteError::Bootstrapping),
        };
        // 字节预算先于实例名额：投递注定被拒时，冷激活只会白白从存储重建一次，再占住实例名额直到 idle。
        let budget = self.reserve_mailbox::<R>(encoded_len)?;
        // 容量先于接管握手：实例或 id 字节已满时握手只会白白向全部前任扇出，
        // 许可证随后续的 early return 自动归还。
        let (instance, id_bytes) = match self.table.try_reserve(id.as_str().len()) {
            Ok(reserved) => reserved,
            Err(_exhausted) => {
                self.metrics
                    .record_activate_reject(ActivateRejectReason::Capacity);
                return Err(ResidentError::Busy.into());
            }
        };
        let claimed = self.admit_claim(&key, &digest, verified_epoch, now)?;
        let fence = self.fence.next();
        let (inbox, receiver) = mpsc::channel(self.settings.capacity_mailbox);
        let shutdown = Arc::new(ShutdownSignal::default());
        let relocate = Arc::new(Notify::new());
        let ownership = Arc::new(OwnershipGuard::new());
        let abort = Arc::new(OnceLock::new());
        let args = ActorArgs {
            id: id.clone(),
            fence,
            receiver,
            shutdown: shutdown.clone(),
            relocate: relocate.clone(),
            ownership: ownership.clone(),
            // 谓词绑定本次冷激活的租约代次：这一代结束之后本机再拿到的归属是新
            // 一次激活，不能让上一代的 actor 继续用陈旧内存状态服务。
            guard: ActivationGuard::new(ownership.leased_token(self.placement.clone(), generation)),
            abort: abort.clone(),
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
        let mut launch = None;
        let handle = self.table.insert_if_absent(
            key.clone(),
            &digest,
            || {
                !self.is_closed()
                    && self.is_admitting()
                    && self.placement.still_owner(
                        &digest,
                        verified_epoch,
                        generation,
                        tokio::time::Instant::now(),
                    )
            },
            || {
                launch = Some(args);
                ResidentSlot::new(
                    inbox,
                    shutdown,
                    relocate,
                    ownership,
                    fence,
                    digest,
                    verified_epoch,
                    abort,
                    instance,
                    id_bytes,
                )
            },
        );
        if let Some(args) = launch {
            actor::spawn::<R>(args);
        }
        if claimed {
            self.table.claim_finish(&key);
        }
        // 提交点复核失败：从 locate_new 到这里全程无 await，但线程可以被
        // SIGSTOP、cgroup 节流或缺页拖过一个 takeover window，期间别的进程已经
        // 接管。两个容量许可证随 early return 自动归还。
        let Some(handle) = handle else {
            self.metrics
                .record_activate_reject(ActivateRejectReason::Stale);
            return Err(ResidentError::Unavailable.into());
        };
        Ok(RouteTarget::Local(handle, budget))
    }

    fn reserve_mailbox<R: Resident>(
        &self,
        encoded_len: usize,
    ) -> Result<MailboxPermit, RouteError> {
        self.table
            .reserve_mailbox_bytes(actor::mailbox_charge::<R>(encoded_len))
            .ok_or_else(|| {
                self.metrics
                    .record_mailbox_reject(MailboxRejectReason::Bytes);
                RouteError::MailboxBytes
            })
    }

    /// 接管门控入口（docs/RESIDENT.md 第 6 节）：只在「本机没有 slot 但 placement 判定本机是 owner」时调用。
    /// `Ok(_)` 才允许立即 reserve+spawn；`Started` 会 spawn 一个独立的后台任务，本次调用和其余分支一样立刻返回错误。
    /// 返回值表示本次调用是否在 ClaimSet 里留下了待撤销的占位。
    fn admit_claim(
        &self,
        key: &ResidentKey,
        digest: &[u8; 16],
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
        let ttl = claim::claim_span(&self.settings);
        match self.table.claim_begin(key, stamp, now, ttl) {
            ClaimAdmission::Proceed => Ok(true),
            ClaimAdmission::Started(round) => {
                self.spawn_claim_handshake(key.clone(), *digest, round);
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
    fn spawn_claim_handshake(&self, key: ResidentKey, digest: [u8; 16], round: u64) {
        let Some(fabric) = self.fabric.clone() else {
            // `can_skip_probe` 在没有集群（未接 fabric）时恒为真，不会走
            // 到这里；防御性兜底，避免真的发生时把 key 卡死在 InFlight。
            self.table.claim_abandon(&key, round);
            return;
        };
        let placement = self.placement.clone();
        let table = self.table.clone();
        let fence = self.fence.clone();
        let settings = self.settings.clone();
        let mut closed = self.closed_signal();
        let target = claim::ClaimRound {
            key: key.clone(),
            digest,
            round,
        };
        self.table.tracker().spawn(async move {
            // 握手任务不在 managed task 组里（每实体一条，逐个注册会把关停变
            // 成 O(n)），改由 drain 信号取消：取消时必须撤掉自己的 InFlight，
            // 否则这个 key 留下一条永不消费的死条目。join 点是表的 tracker。
            tokio::select! {
                _ = closed.wait_for(|closed| *closed) => table.claim_abandon(&key, round),
                () = claim::run_handshake(fabric, placement, table.clone(), fence, target, settings) => {}
            }
        });
    }
}
