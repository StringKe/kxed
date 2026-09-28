use super::Work;
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::{CancelOutcome, TaskOptions, TaskService, TaskSubmitError};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const ITEM_LANE: u8 = 2;
const BYTE_LANE: u8 = 3;
/// 5s 延迟让接纳的条目在到期前一直占住 scheduled 容量，期间所有等待方只能在 admission deadline 超时。
const DELAY: Duration = Duration::from_secs(5);
/// 48KiB 载荷让 128MiB 字节预算在约 2730 条时先于 4096 条目上限耗尽。
const BYTE_PADDING: usize = 48 * 1024;
/// result 预留在接纳时取得：4096 条 scheduled 加 ready 与保留中的结果会超过默认 4096，放大它才不先卡住 result 边界。
const RESULT_ITEMS: usize = 16_384;
const HORIZON_EVERY: u64 = 32;
const WORKERS: usize = 256;

#[derive(Clone, Copy)]
enum Shape {
    Delayed,
    AtHorizon,
    BeyondHorizon,
}

pub(in crate::drivers) async fn scheduled_queue(window: Duration) -> Result<Report, String> {
    let mut settings = super::settings();
    settings.result_items = RESULT_ITEMS;
    let horizon = settings.scheduled_horizon;
    let p99_limit = super::p99_limit(&settings);
    let items = super::start(settings.clone())?;
    let bytes = super::start(settings)?;
    let options = TaskOptions::new(64).map_err(|error| error.to_string())?;
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let (items, bytes, options) = (items.clone(), bytes.clone(), options.clone());
        move || -> LoadFuture {
            let n = turn.fetch_add(1, Ordering::Relaxed);
            let (service, lane, padding) = if n.is_multiple_of(2) {
                (items.clone(), ITEM_LANE, 0)
            } else {
                (bytes.clone(), BYTE_LANE, BYTE_PADDING)
            };
            let shape = match (n % 2, (n / 2) % HORIZON_EVERY) {
                (0, 0) => Shape::AtHorizon,
                (0, 1) => Shape::BeyondHorizon,
                _ => Shape::Delayed,
            };
            let options = options.clone();
            Box::pin(async move {
                let work = Work::new(lane, Duration::ZERO, padding);
                submit(&service, work, shape, horizon, options).await
            })
        }
    };
    let probe = {
        let items = items.clone();
        async move {
            let service = &items;
            let handle = super::admit_eventually(|| {
                service.submit_after(
                    Work::new(ITEM_LANE, Duration::ZERO, 0),
                    Duration::from_millis(10),
                    options.clone(),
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

/// 恰好 horizon 的延迟与普通延迟同样排队等容量，接纳后立刻取消以免 30 天的条目永久占位；超出 horizon 在接纳前以 `InvalidTrigger` 拒绝。
async fn submit(
    service: &TaskService,
    work: Work,
    shape: Shape,
    horizon: Duration,
    options: TaskOptions,
) -> Result<Outcome, String> {
    match shape {
        Shape::Delayed => {
            let handle = super::admission(service.submit_after(work, DELAY, options).await)?;
            Ok(super::admitted(&handle))
        }
        Shape::AtHorizon => {
            let Some(handle) =
                super::admission(service.submit_after(work, horizon, options).await)?
            else {
                return Ok(Outcome::Rejected);
            };
            match handle.cancel().await {
                Ok(CancelOutcome::Cancelled) => Ok(Outcome::Accepted),
                other => Err(format!("cancel of a Task at the horizon: {other:?}")),
            }
        }
        Shape::BeyondHorizon => {
            let beyond = horizon + Duration::from_millis(1);
            match service.submit_after(work, beyond, options).await {
                Err(TaskSubmitError::InvalidTrigger(_)) => {
                    super::yielded(Ok(Outcome::Rejected)).await
                }
                Ok(_) => Err("a delay beyond the scheduled horizon was admitted".into()),
                Err(error) => Err(format!("beyond-horizon submit: {error}")),
            }
        }
    }
}
