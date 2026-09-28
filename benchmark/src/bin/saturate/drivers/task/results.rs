use super::Work;
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::{InstanceTrigger, TaskOptions, TaskService};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const ITEM_LANE: u8 = 4;
const BYTE_LANE: u8 = 5;
/// 默认 5min 与 5s 走同一条「持有到 TTL 才归还」路径；5s 让 60s 窗口经历多轮占满与回收，并让恢复探针能在 10s 内拿到槽位。
const RESULT_TTL: Duration = Duration::from_secs(5);
/// pending 期间按声明上限预留，完成后才收缩到实际 wire；64000 字节让 128MiB 在约 2097 条 pending 时耗尽。
const RESERVATION: usize = 64_000;
/// ready 最多 1024 条，装不下 2097 条 pending；延迟 10s 的 scheduled 条目同样持有预留，且期间不释放。
const DELAY: Duration = Duration::from_secs(10);
const WORKERS: usize = 256;

/// 条目服务跑瞬时 Task 并立即读结果，4096 条保留结果在 TTL 内一直占位；字节服务靠 pending 的 64000 字节预留顶住 128MiB。
pub(in crate::drivers) async fn result_ownership(window: Duration) -> Result<Report, String> {
    let mut settings = super::settings();
    settings.result_ttl = RESULT_TTL;
    let p99_limit = super::p99_limit(&settings);
    let items = super::start(settings.clone())?;
    let bytes = super::start(settings)?;
    let small = TaskOptions::new(64).map_err(|error| error.to_string())?;
    let reserved = TaskOptions::new(RESERVATION).map_err(|error| error.to_string())?;
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let (items, bytes, small) = (items.clone(), bytes.clone(), small.clone());
        move || -> LoadFuture {
            let item_lane = turn.fetch_add(1, Ordering::Relaxed).is_multiple_of(2);
            let (items, bytes, small, reserved) = (
                items.clone(),
                bytes.clone(),
                small.clone(),
                reserved.clone(),
            );
            Box::pin(async move {
                if item_lane {
                    owned_result(&items, small).await
                } else {
                    let work = Work::new(BYTE_LANE, Duration::ZERO, 0);
                    let handle = super::admission(bytes.submit_after(work, DELAY, reserved).await)?;
                    Ok(super::admitted(&handle))
                }
            })
        }
    };
    let probe = {
        let items = items.clone();
        async move {
            let service = &items;
            let handle = super::admit_eventually(|| {
                service.submit(
                    Work::new(ITEM_LANE, Duration::ZERO, 0),
                    InstanceTrigger::Now,
                    small.clone(),
                )
            })
            .await?;
            super::succeeded(&handle).await
        }
    };
    let plan = Plan {
        concurrency: WORKERS,
        p99_limit,
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    super::finish(&[&items, &bytes], report).await
}

/// 接纳后结果必须在 TTL 内可读：满载时被提前淘汰的结果会以 `ResultExpired` 暴露为错误。
async fn owned_result(service: &TaskService, options: TaskOptions) -> Result<Outcome, String> {
    let work = Work::new(ITEM_LANE, Duration::ZERO, 0);
    let Some(handle) = super::admission(service.submit(work, InstanceTrigger::Now, options).await)?
    else {
        return Ok(Outcome::Rejected);
    };
    super::succeeded(&handle).await?;
    Ok(Outcome::Accepted)
}
