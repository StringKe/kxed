//! SQL 与 Redis 共用的 Cron 多进程故障场景：executor crash、调度者 SIGSTOP、多进程共享计划、drain 时在飞 occurrence 与 CatchUp 补跑中途 drain。

mod drain;
mod faults;
mod worker;

pub use drain::{catch_up_interrupted_by_drain, drained_executor_settles_once};
pub use faults::{
    killed_executor_recovers, shared_schedules_trigger_once, stopped_scheduler_is_replaced,
};
pub use worker::{serve, CronWorker};

use jiff::{Timestamp, ZonedDateTime};
use kxed_core::testing::{EVENT_LIMIT, UNTESTED_LEASE};
use kxed_core::AppCtxAccess as _;
use kxed_runtime::task::storage::{TaskStore, TaskStoreError};
use kxed_runtime::task::{
    CronHandle, CronOccurrence, CronOccurrenceCursor, CronReadError, CronSchedule, NormalTask,
    TaskCtx, TaskMode, TaskService, TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use worker::{append, CronHost};

fn settings() -> TaskSettings {
    let mut settings = crate::service_support::settings();
    settings.result_ttl = UNTESTED_LEASE;
    settings
}

/// 后端只提供存储连接与子进程入口；场景负责 host、目录、停机窗口与断言。
pub trait Backend {
    fn store(&self) -> Arc<dyn TaskStore>;

    /// 已带上子进程入口参数与连接变量的命令。
    fn command(&self) -> Command;

    async fn pause(&self, worker: &mut CronWorker) {
        worker.signal("-STOP");
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct CronProcessTask {
    pub delay_ms: u64,
}

impl TaskSpec for CronProcessTask {
    type Output = u32;
    type Error = String;
    const KEY: u64 = 44_350;
    const NAME: &'static str = "test.cron-process";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for CronProcessTask {
    async fn run(self, ctx: &TaskCtx) -> Result<u32, String> {
        let state = ctx.app().state::<CronHost>().unwrap();
        append(&state.log, &format!("started:{}", ctx.id()));
        tokio::time::sleep(Duration::from_millis(self.delay_ms)).await;
        append(&state.log, &format!("finished:{}", ctx.id()));
        Ok(state.host)
    }
}

/// 毫秒时刻换成 UTC 日历字段，供测试拼 cron 表达式。
fn utc(millis: i64) -> ZonedDateTime {
    Timestamp::from_millisecond(millis)
        .unwrap()
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
}

/// 从存储时钟三秒后起每秒一次、共 `count` 次的计划，与首次到期时刻；区间跨分钟时整体移到下一分钟开头。
/// 登记在慢库上可能耗时一秒以上，余量不足时首个时刻在登记前即已到期，计划会被拒绝。被测对象为按秒边界触发，首个时刻取存储时钟之后的固定余量。
async fn window(store: &dyn TaskStore, count: i64) -> (CronSchedule, i64) {
    let now = store.clock_unix_ms().await.unwrap();
    let mut start = now / 1_000 + 3;
    if start % 60 + count > 60 {
        start = (start / 60 + 1) * 60;
    }
    let at = utc(start * 1_000);
    let second = u32::try_from(at.second()).unwrap();
    let seconds = if count == 1 {
        second.to_string()
    } else {
        format!("{second}-{}", second + u32::try_from(count).unwrap() - 1)
    };
    let expression = format!(
        "{seconds} {} {} {} {} * {}",
        at.minute(),
        at.hour(),
        at.day(),
        at.month(),
        at.year()
    );
    (CronSchedule::parse(expression).unwrap(), start * 1_000)
}

async fn schedule(
    store: &Arc<dyn TaskStore>,
    expression: CronSchedule,
    delay_ms: u64,
) -> CronHandle<CronProcessTask> {
    schedule_all(store, expression, [delay_ms]).await.remove(0)
}

/// 不调度的生产者登记计划后立即停止，occurrence 只能由子进程触发；输入不同的同一表达式是不同的计划。
async fn schedule_all(
    store: &Arc<dyn TaskStore>,
    expression: CronSchedule,
    delays: impl IntoIterator<Item = u64>,
) -> Vec<CronHandle<CronProcessTask>> {
    let mut settings = settings();
    settings.scheduling_enabled = false;
    let producer = TaskService::with_storage(settings, Default::default(), store.clone())
        .await
        .unwrap();
    producer.register_normal::<CronProcessTask>().unwrap();
    let mut plans = Vec::new();
    for delay_ms in delays {
        let task = CronProcessTask { delay_ms };
        plans.push(
            producer
                .schedule_cron(expression.clone(), task)
                .await
                .unwrap(),
        );
    }
    producer.shutdown().await.unwrap();
    plans
}

async fn wait_occurrences(
    plan: &CronHandle<CronProcessTask>,
    count: usize,
) -> Vec<CronOccurrence<CronProcessTask>> {
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            match plan.occurrences(CronOccurrenceCursor::Start, 32).await {
                Ok(records) if records.len() >= count => return records,
                Ok(_)
                | Err(CronReadError::Storage(
                    TaskStoreError::Unavailable | TaskStoreError::Overloaded,
                )) => {}
                Err(error) => panic!("{error:?}"),
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

/// 计划只推进过一次：恰有一个 occurrence，游标已经没有下一次。
async fn advanced_once(store: &Arc<dyn TaskStore>, plan: &CronHandle<CronProcessTask>) {
    let records = plan
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    exhausted(store, plan).await;
}

async fn exhausted(store: &Arc<dyn TaskStore>, plan: &CronHandle<CronProcessTask>) {
    let stored = store.get_cron(plan.id()).await.unwrap().unwrap();
    assert_eq!(stored.next_due_unix_ms, None);
}
