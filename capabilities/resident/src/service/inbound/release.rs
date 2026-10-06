//! `KIND_RESIDENT_RELEASE` 的 owner 侧判定（docs/RESIDENT.md 第 6 节）：`Absent`（本机没有该 slot
//! 且不会再冷激活它）/ `Retained`（我的视图仍判定我是 owner，或请求方不是视图判定的接任者）/
//! `Released`（在 `release_timeout` 内完成停用）/ `Busy`（未完成）。

use super::ResidentService;
use crate::metrics::ReleaseOutcome;
use crate::placement::Locate;
use crate::table::{ResidentHandle, ResidentKey};
use crate::wire::{ResidentReleaseOutcome, ResidentReleaseReply};
use crate::{Resident, ResidentId};
use kxed_fabric::NodeId;
use std::sync::Arc;

/// 「本机没有这个实体」的应答仍然携带 fence 高水位：本机可能刚刚才把它停用，
/// 接管方必须拿到这个值才能发出更大的 fence。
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
    // drain 已向全部 slot 广播停机并撤销归属，此后 watch loop 已停、视图冻结：再按视图回
    // `Retained` 会让接管方一直重试到本进程退出，最终退化成等满 `departed_hold`。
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

/// 没有 slot 时的判定；`Err` 表示复核时出现了 slot，交回调用方按已激活处理。没有 slot 不等于
/// 「不是 owner」：本机可能只是还没冷激活，只认 Local 一种，degraded 或租约失效的进程无法冷激活。
/// 停止接纳之后不再看视图：`route()` 在分片写锁内复核 `is_admitting()`，而它只会由真变假。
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
    // 两次查表之间本机可能按旧视图插入了 slot；判定之后的插入必须在分片写锁内通过对这份或更新视图的复核。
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

/// fence 高水位在停用完成之后才读：这样它必然覆盖本机对该实体发放过的最后
/// 一个 fence，接管方 `max + 1` 之后的写入一定赢过前任的任何迟到写入。
fn reply_with_fence(
    service: &Arc<ResidentService>,
    outcome: ResidentReleaseOutcome,
) -> ResidentReleaseReply {
    ResidentReleaseReply::new(outcome, service.fence().high_water())
}
