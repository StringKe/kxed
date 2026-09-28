use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::{
    task, CronCancelOutcome, CronHandle, CronOccurrenceCursor, CronSchedule, CronScheduleError,
    NormalTask, TaskContext, TaskFuture, TaskOptions, TaskService,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 每秒触发：全部 schedule 在同一秒边界同时到期，occurrence 需求按秒成批出现。
const EVERY_SECOND: &str = "* * * * * * *";
/// schedule 被接纳后保留 2s 再取消，满载时新 schedule 只能等槽位。
const HOLD: Duration = Duration::from_secs(2);
/// occurrence 槽位持有到结果 TTL；2s 让 1024 条每秒触发的 schedule 需要 2048 个槽位，默认 5min 同样超限但恢复探针无法在 10s 内拿到槽位。
const OCCURRENCE_TTL: Duration = Duration::from_secs(2);
const GAUGE_EVERY: u64 = 64;
const WORKERS: usize = 256;
const DEFERRED: &str = "kxed_task_cron_occurrence_total{outcome=\"deferred\"} ";
const OCCURRENCES: &str = "kxed_task_cron_occurrences ";

/// `sequence` 让每条 schedule 内容不同：同内容的 schedule 复用同一个 id，不会占用新槽位。
#[task(mode = "normal", output = u64, error = String, max_input = 64, max_result = 64)]
pub(super) struct Tick {
    sequence: u64,
}

impl NormalTask for Tick {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<u64, String>> {
        Box::pin(async move { Ok(self.sequence) })
    }
}

type Failure = Arc<Mutex<Option<String>>>;

/// schedule 槽位以 `AdmissionTimeout` 有界拒绝；occurrence 槽位满时框架只做延后，由探针读 `deferred` 计数证明它确实超限。
pub(in crate::drivers) async fn cron_capacity(window: Duration) -> Result<Report, String> {
    let mut settings = super::settings();
    settings.result_ttl = OCCURRENCE_TTL;
    let occurrence_limit = settings.cron_occurrences;
    let p99_limit = super::p99_limit(&settings);
    let service = super::start(settings)?;
    let schedule = CronSchedule::parse(EVERY_SECOND).map_err(|error| error.to_string())?;
    let options = TaskOptions::new(64).map_err(|error| error.to_string())?;
    let failure: Failure = Arc::new(Mutex::new(None));
    let sequence = Arc::new(AtomicU64::new(0));
    let load = {
        let (service, schedule, options, failure) = (
            service.clone(),
            schedule.clone(),
            options.clone(),
            failure.clone(),
        );
        move || -> LoadFuture {
            let n = sequence.fetch_add(1, Ordering::Relaxed);
            let (service, schedule, options, failure) = (
                service.clone(),
                schedule.clone(),
                options.clone(),
                failure.clone(),
            );
            Box::pin(async move {
                if n.is_multiple_of(GAUGE_EVERY) {
                    let held = metric(&service, OCCURRENCES)?;
                    if held > occurrence_limit as u64 {
                        return Err(format!(
                            "{held} Cron occurrences held, capacity is {occurrence_limit}"
                        ));
                    }
                }
                match service
                    .schedule_cron(Tick { sequence: n }, schedule, options)
                    .await
                {
                    Ok(handle) => {
                        tokio::spawn(release(handle, failure));
                        Ok(Outcome::Accepted)
                    }
                    Err(CronScheduleError::AdmissionTimeout) => Ok(Outcome::Rejected),
                    Err(error) => Err(format!("schedule_cron: {error}")),
                }
            })
        }
    };
    let probe = {
        let service = service.clone();
        async move {
            let handle = loop {
                match service
                    .schedule_cron(
                        Tick { sequence: u64::MAX },
                        schedule.clone(),
                        options.clone(),
                    )
                    .await
                {
                    Ok(handle) => break handle,
                    Err(CronScheduleError::AdmissionTimeout) => continue,
                    Err(error) => return Err(format!("probe schedule_cron: {error}")),
                }
            };
            let ran = first_occurrence(&handle).await;
            let cancelled = handle.cancel().await;
            ran?;
            cancelled.map_err(|error| format!("probe cancel: {error}"))?;
            if let Some(error) = failure
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .take()
            {
                return Err(error);
            }
            match metric(&service, DEFERRED)? {
                0 => Err("Cron occurrence capacity was never exceeded".into()),
                _ => Ok(()),
            }
        }
    };
    let plan = Plan {
        concurrency: WORKERS,
        p99_limit,
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    super::finish(&[&service], report).await
}

async fn release(handle: CronHandle<Tick>, failure: Failure) {
    tokio::time::sleep(HOLD).await;
    match handle.cancel().await {
        Ok(CronCancelOutcome::Cancelled | CronCancelOutcome::AlreadyCancelled) => {}
        other => {
            failure
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .get_or_insert(format!("Cron cancel: {other:?}"));
        }
    }
}

async fn first_occurrence(handle: &CronHandle<Tick>) -> Result<(), String> {
    loop {
        let occurrences = handle
            .occurrences(CronOccurrenceCursor::Start, 1)
            .await
            .map_err(|error| format!("probe occurrences: {error}"))?;
        if let Some(occurrence) = occurrences.first() {
            return super::succeeded(occurrence.handle()).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn metric(service: &TaskService, prefix: &str) -> Result<u64, String> {
    service
        .render_metrics()
        .lines()
        .find_map(|line| line.strip_prefix(prefix))
        .and_then(|value| value.trim().parse().ok())
        .ok_or_else(|| format!("Task metrics lack {}", prefix.trim_end()))
}
