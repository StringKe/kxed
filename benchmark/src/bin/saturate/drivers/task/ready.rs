use super::Work;
use crate::run::{long_cycle, saturate, LoadFuture, Overflow, Plan, Report};
use kxed::{InstanceTrigger, TaskOptions};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const ITEM_LANE: u8 = 0;
const BYTE_LANE: u8 = 1;
/// 每条 250ms 让每个服务每秒只腾出 256 个 ready 槽，512 个等待方排队约 2s，越过 1s admission deadline；
/// 撤负载后约 4s 排空积压，恢复探针不被 FIFO 积压挡住。
const WORK: Duration = Duration::from_millis(250);
/// 48KiB 载荷让 64MiB 字节预算在约 1365 条时耗尽。
const BYTE_PADDING: usize = 48 * 1024;
/// 单条声明最多约 61KiB，默认 1024 条永远装不满 64MiB；字节服务只放大条目上限，让默认字节预算先成为瓶颈。
const BYTE_SERVICE_ITEMS: usize = 2_048;
const WORKERS: usize = 1_024;

/// 条目服务用空载荷顶住默认 1024 条，字节服务用 48KiB 载荷顶住默认 64MiB。
pub(in crate::drivers) async fn ready_queue(window: Duration) -> Result<Report, String> {
    let settings = super::settings();
    let concurrency = settings.running_concurrency;
    let p99_limit = super::p99_limit(&settings);
    let items = super::start(settings.clone())?;
    let mut byte_settings = settings;
    byte_settings.ready_items = BYTE_SERVICE_ITEMS;
    let bytes = super::start(byte_settings)?;
    super::reset_peak(ITEM_LANE);
    super::reset_peak(BYTE_LANE);
    let options = TaskOptions::new(64).map_err(|error| error.to_string())?;
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let (items, bytes, options) = (items.clone(), bytes.clone(), options.clone());
        move || -> LoadFuture {
            let (service, lane, padding) = if turn.fetch_add(1, Ordering::Relaxed).is_multiple_of(2)
            {
                (items.clone(), ITEM_LANE, 0)
            } else {
                (bytes.clone(), BYTE_LANE, BYTE_PADDING)
            };
            let options = options.clone();
            Box::pin(async move {
                let work = Work::new(lane, WORK, padding);
                let handle =
                    super::admission(service.submit(work, InstanceTrigger::Now, options).await)?;
                super::check_running(lane, concurrency)?;
                Ok(super::admitted(&handle))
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
    let report = saturate(long_cycle(window), plan, load, probe).await;
    super::finish(&[&items, &bytes], report).await
}
