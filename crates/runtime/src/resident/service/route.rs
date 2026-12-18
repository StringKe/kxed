//! `route::<R>` 归属选路、冷激活落表与后台接管门控启动。

use super::ResidentService;
use crate::fabric::NodeId;
use crate::resident::actor::{self, ActorArgs};
use crate::resident::contract::effective_idle_timeout;
use crate::resident::error::ResidentError;
use crate::resident::metrics::{ActivateRejectReason, MailboxRejectReason};
use crate::resident::ownership::{ActivationGuard, OwnershipGuard};
use crate::resident::placement::{claim, Locate};
use crate::resident::table::{
    ClaimAdmission, ClaimStamp, MailboxPermit, ResidentHandle, ResidentKey, ResidentSlot,
    ShutdownSignal,
};
use crate::resident::{Resident, ResidentId};
use kxed_core::plugin::PluginActivation;
use std::sync::{Arc, OnceLock};
use tokio::sync::{mpsc, Notify};

/// `route::<R>` 的选路结论：本机持有归属时交出本地句柄与邮箱字节许可，否则交出当前视图判定的远端节点。
pub(crate) enum RouteTarget {
    Local(ResidentHandle, MailboxPermit),
    Foreign(NodeId),
}

/// `route::<R>` 失败分类；单独保留 `Bootstrapping` 以便调用方等待首次租约就绪。
pub(crate) enum RouteError {
    Resident(ResidentError),
    /// 进程级邮箱字节预算耗尽；对 `call` 映射为 `Busy`，对入站 `notify` 单独记录丢弃原因。
    MailboxBytes,
    Bootstrapping,
}

impl From<ResidentError> for RouteError {
    fn from(error: ResidentError) -> Self {
        Self::Resident(error)
    }
}

impl ResidentService {
    pub(crate) fn with_activation(mut self, activation: PluginActivation) -> Self {
        self.activation = Some(activation);
        self
    }

    pub(crate) fn is_activated(&self) -> bool {
        self.activation
            .as_ref()
            .is_none_or(PluginActivation::is_active)
    }

    /// 本地调用与远端入站帧共用的选路入口，在单次视图快照读取中完成归属判定、容量预留与冷激活。
    pub(crate) fn route<R: Resident>(
        &self,
        id: &ResidentId,
        encoded_len: usize,
    ) -> Result<RouteTarget, RouteError> {
        if self.is_closed() {
            return Err(ResidentError::Closed.into());
        }
        if !self.is_activated() {
            return Err(ResidentError::Unavailable.into());
        }
        let key = ResidentKey {
            kind: R::KEY,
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
                    // 差分轮转尚未扫到该已失去归属的本地 slot，在路由热路径主动通知其让出停用。
                    handle.yield_ownership();
                    Ok(RouteTarget::Foreign(node))
                }
                Locate::Degraded | Locate::LeaseExpired => Err(ResidentError::Unavailable.into()),
                Locate::Bootstrapping => Err(RouteError::Bootstrapping),
            };
        }
        if !self.is_admitting() {
            self.metrics
                .record_activate_reject(ActivateRejectReason::Draining);
            return Err(ResidentError::Unavailable.into());
        }
        // 在租约校验前先读取代次，使提交点复核区间完整覆盖整个冷激活准备过程。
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
        // 先预留邮箱字节与实例配额，再进入接管门控，避免容量耗尽时无谓发起跨节点释放探测。
        let budget = self.reserve_mailbox::<R>(encoded_len)?;
        let (instance, id_bytes) = match self.table.try_reserve(id.as_str().len()) {
            Ok(reserved) => reserved,
            Err(_exhausted) => {
                self.metrics
                    .record_activate_reject(ActivateRejectReason::Capacity);
                return Err(ResidentError::Busy.into());
            }
        };
        let claimed = self.admit_claim(&key, &digest, verified_epoch, now)?;
        let Some(fence) = self.fence.next() else {
            if claimed {
                self.table.claim_finish(&key);
            }
            self.metrics
                .record_activate_reject(ActivateRejectReason::Degraded);
            return Err(ResidentError::Unavailable.into());
        };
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
            // 绑定当前租约代次，防止低代次的 actor 在进程恢复租约后继续凭过期内存状态服务。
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
                    && self.is_activated()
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

    /// 冷激活接管门控检查：返回是否需要在 slot 落表后清理 `ClaimSet` 中的 `Cleared` 标记。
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

    /// 为首次进入 `InFlight` 的 key 派生独立后台接管握手任务，与触发它的单次调用生命周期解耦。
    fn spawn_claim_handshake(&self, key: ResidentKey, digest: [u8; 16], round: u64) {
        let Some(fabric) = self.fabric.clone() else {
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
            tokio::select! {
                _ = closed.wait_for(|closed| *closed) => table.claim_abandon(&key, round),
                () = claim::run_handshake(fabric, placement, table.clone(), fence, target, settings) => {}
            }
        });
    }
}
