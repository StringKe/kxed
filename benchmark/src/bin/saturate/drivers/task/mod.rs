//! 进程内 `TaskService` 容量边界的超限驱动，只经 `ctx.submit` 与 `TaskSettings` 施压。

mod cron;
mod grace;
mod graph;
mod ready;
mod results;
mod scheduled;

pub(super) use cron::cron_capacity;
pub(super) use grace::{terminal_grace, Backend};
pub(super) use graph::graph_children;
pub(super) use ready::ready_queue;
pub(super) use results::result_ownership;
pub(super) use scheduled::scheduled_queue;

use crate::run::{Outcome, Report};
use kxed::prelude::*;
use kxed::task::{TaskHandle, TaskOutcome, TaskService, TaskSpec, TaskSubmitError};
use kxed_runtime::task::TaskSettings;
use std::fmt::Debug;
use std::future::IntoFuture;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// 计时与调度抖动余量，只叠加在由 admission deadline 推出的 p99 上限之上。
const SLACK: Duration = Duration::from_millis(250);
/// 结果保留期只决定 result 槽位多久回收；非 result 边界的驱动缩短它，避免 result 容量先于被测边界卡住。
const SHORT_RESULT_TTL: Duration = Duration::from_secs(1);
const LANES: usize = 8;

static ACTIVE: [AtomicUsize; LANES] = [const { AtomicUsize::new(0) }; LANES];
static PEAK: [AtomicUsize; LANES] = [const { AtomicUsize::new(0) }; LANES];

/// 声明上限受跨进程单帧约束（输入约 61KiB、结果约 63KiB），48KiB 载荷与 64000 字节结果预留都在其内。
#[derive(Serialize, Deserialize)]
pub(super) struct Work {
    lane: u8,
    sleep_ms: u64,
    padding: Bytes,
}

impl Work {
    fn new(lane: u8, sleep: Duration, padding: usize) -> Self {
        Self {
            lane,
            sleep_ms: sleep.as_millis() as u64,
            padding: Bytes::from(vec![7; padding]),
        }
    }
}

#[task(max_input = 49_216, max_result = 64_000)]
impl NormalTask for Work {
    async fn run(self, _: &TaskCtx) -> Result<u64, String> {
        let _running = Running::enter(self.lane);
        if self.sleep_ms == 0 {
            tokio::task::yield_now().await;
        } else {
            tokio::time::sleep(Duration::from_millis(self.sleep_ms)).await;
        }
        Ok(self.padding.len() as u64)
    }
}

struct Running(usize);

impl Running {
    fn enter(lane: u8) -> Self {
        let lane = usize::from(lane) % LANES;
        let active = ACTIVE[lane].fetch_add(1, Ordering::AcqRel) + 1;
        PEAK[lane].fetch_max(active, Ordering::AcqRel);
        Self(lane)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        ACTIVE[self.0].fetch_sub(1, Ordering::AcqRel);
    }
}

fn reset_peak(lane: u8) {
    PEAK[usize::from(lane) % LANES].store(0, Ordering::Release);
}

/// 同时运行的 `Work` 超过 Normal 并发上限即判为错误，而不是计入拒绝。
fn check_running(lane: u8, limit: usize) -> Result<(), String> {
    let peak = PEAK[usize::from(lane) % LANES].load(Ordering::Acquire);
    if peak > limit {
        return Err(format!(
            "{peak} Tasks ran at once, Normal concurrency is {limit}"
        ));
    }
    Ok(())
}

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.result_ttl = SHORT_RESULT_TTL;
    settings
}

fn start(settings: TaskSettings) -> Result<AppCtx, String> {
    let service = TaskService::new(settings).map_err(|error| format!("TaskService: {error}"))?;
    kxed_bench::tasks::ctx(&service)
}

/// 被拒的调用恰好在 admission deadline 返回，被接纳的调用不会等得更久。
fn p99_limit(settings: &TaskSettings) -> Duration {
    settings.admission_timeout + SLACK
}

/// 队列满在期限后报 `AdmissionTimeout`、结果保留区满立即报 `ResultsFull`，两者是容量满的有界拒绝，其余错误都不属于超限合同。
fn admission<T: TaskSpec>(
    result: Result<TaskHandle<T>, TaskSubmitError>,
) -> Result<Option<TaskHandle<T>>, String> {
    match result {
        Ok(handle) => Ok(Some(handle)),
        Err(TaskSubmitError::AdmissionTimeout | TaskSubmitError::ResultsFull) => Ok(None),
        Err(error) => Err(format!("submit: {error}")),
    }
}

fn admitted<T>(handle: &Option<T>) -> Outcome {
    if handle.is_some() {
        Outcome::Accepted
    } else {
        Outcome::Rejected
    }
}

/// 探针撤负载后仍可能撞上尚未回收的容量，超时就重试，整体时限由探针窗口约束。
async fn admit_eventually<T, F, Fut>(mut submit: F) -> Result<TaskHandle<T>, String>
where
    T: TaskSpec,
    F: FnMut() -> Fut,
    Fut: IntoFuture<Output = Result<TaskHandle<T>, TaskSubmitError>>,
{
    loop {
        if let Some(handle) = admission(submit().await)? {
            return Ok(handle);
        }
        // `ResultsFull` 不等待就返回，不退避会空转占满 CPU。
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

async fn succeeded<T>(handle: &TaskHandle<T>) -> Result<(), String>
where
    T: TaskSpec,
    T::Output: Debug,
    T::Error: Debug,
{
    let outcome = handle
        .outcome()
        .await
        .map_err(|error| format!("Task result: {error}"))?;
    match outcome.as_ref() {
        TaskOutcome::Succeeded(_) => Ok(()),
        other => Err(format!("Task did not succeed: {other:?}")),
    }
}

async fn finish(services: &[&AppCtx], report: Result<Report, String>) -> Result<Report, String> {
    let mut errors = Vec::new();
    for ctx in services {
        let Some(service) = ctx.state::<TaskService>() else {
            errors.push("Task shutdown: TaskService missing".into());
            continue;
        };
        if let Err(error) = service.shutdown().await {
            errors.push(format!("Task shutdown: {error}"));
        }
    }
    match report {
        Ok(report) if errors.is_empty() => Ok(report),
        Ok(_) => Err(errors.join("; ")),
        Err(error) => {
            errors.insert(0, error);
            Err(errors.join("; "))
        }
    }
}
