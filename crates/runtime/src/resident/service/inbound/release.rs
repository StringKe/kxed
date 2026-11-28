//! `KIND_RESIDENT_RELEASE` 入站判定：按本地槽位、视图归属与停用进度返回 `Absent`、`Retained`、`Released` 或 `Busy`。

use super::ResidentService;
use crate::fabric::NodeId;
use crate::resident::metrics::ReleaseOutcome;
use crate::resident::placement::Locate;
use crate::resident::table::{ResidentHandle, ResidentKey};
use crate::resident::wire::{ResidentReleaseOutcome, ResidentReleaseReply};
use crate::resident::{Resident, ResidentId};
use std::sync::Arc;

/// `Absent` 应答同样携带本机 fence 高水位，确保本机刚停用实体后接管方仍能发出严格递增的 fence。
pub(super) fn absent(fence: u64) -> ResidentReleaseReply {
    ResidentReleaseReply::new(ResidentReleaseOutcome::Absent, fence)
}

pub(crate) async fn accept_release<R: Resident>(
    service: &Arc<ResidentService>,
    id: ResidentId,
    source: Option<NodeId>,
) -> ResidentReleaseReply {
    let key = ResidentKey {
        kind: R::KEY,
        id: id.clone(),
    };
    let digest = id.digest::<R>();
    let table = service.table();
    let handle = match table.get(&key, &digest) {
        Some(handle) => handle,
        None => match cold_verdict(service, &key, &digest) {
            Ok(reply) => return reply,
            Err(handle) => handle,
        },
    };
    // `drain` 后监控循环已停且归属已全局撤销，跳过冻结视图核验直接等待槽位清空，避免误回 `Retained` 拖慢停机交接。
    let closing = service.is_closed();
    if !closing && !taker_is(service, &handle, &digest, source) {
        service.metrics().record_release(ReleaseOutcome::Retained);
        return reply_with_fence(service, ResidentReleaseOutcome::Retained);
    }
    if !closing {
        handle.yield_ownership();
    }
    let release_timeout = service.settings().placement_release_timeout;
    match tokio::time::timeout(release_timeout, table.wait_absent(&key, &digest)).await {
        Ok(()) => {
            service.metrics().record_release(ReleaseOutcome::Released);
            reply_with_fence(service, ResidentReleaseOutcome::Released)
        }
        Err(_elapsed) => {
            service.metrics().record_release(ReleaseOutcome::Busy);
            reply_with_fence(service, ResidentReleaseOutcome::Busy)
        }
    }
}

/// 本地无活跃 slot 时的释放判定：若仍允许接纳新激活且当前视图判定本机持有归属则返回 `Retained`，否则复核本地表未新增 slot 后返回 `Absent`。
fn cold_verdict(
    service: &Arc<ResidentService>,
    key: &ResidentKey,
    digest: &[u8; 16],
) -> Result<ResidentReleaseReply, ResidentHandle> {
    let now = tokio::time::Instant::now();
    if service.is_admitting()
        && matches!(
            service.placement().locate_new(digest, now),
            Locate::Local(_)
        )
    {
        service.metrics().record_release(ReleaseOutcome::Retained);
        return Ok(reply_with_fence(service, ResidentReleaseOutcome::Retained));
    }
    // 复核两次查表之间是否并发插入了新 slot。
    match service.table().get(key, digest) {
        Some(handle) => Err(handle),
        None => {
            service.metrics().record_release(ReleaseOutcome::Absent);
            Ok(absent(service.fence().high_water()))
        }
    }
}

/// 停用活跃 slot 只听本机视图判定的接任者：任何持有组 PSK 的成员都能发这个 kind，伪造的 release 不能停掉实体。
/// 视图滞后时接任者得到 `Retained` 后退避重试；degraded 或租约失效的本机不续约，租约到期回收后改答 `Absent`。
fn taker_is(
    service: &ResidentService,
    handle: &ResidentHandle,
    digest: &[u8; 16],
    source: Option<NodeId>,
) -> bool {
    let now = tokio::time::Instant::now();
    match service
        .placement()
        .locate_existing(digest, &handle.verified_epoch, now)
    {
        Locate::Foreign(owner) => source == Some(owner),
        _ => false,
    }
}

/// 在停用完成后读取 fence 高水位，确保涵盖本机为该实体发放的最后一个值。
fn reply_with_fence(
    service: &Arc<ResidentService>,
    outcome: ResidentReleaseOutcome,
) -> ResidentReleaseReply {
    ResidentReleaseReply::new(outcome, service.fence().high_water())
}
