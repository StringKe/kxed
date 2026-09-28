mod tasks;

use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::{
    InstanceTrigger, MapEmitError, TaskFailure, TaskOptions, TaskOutcome, TaskService, TaskSpec,
};
use std::fmt::Debug;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tasks::{Fanout, Heavy, Spread};

/// 默认 128MiB 需要约 2097 个同时 pending 的满额 child，只能靠多个 root 各自持有上千个 child，它们会占满执行槽让 root 时延失去上界。
/// 全局服务只把 child 结果预算压到 4 个满额 child：仍是同一个进程级 FIFO 容量池与同一个 admission deadline，只是许可数不同。
const GLOBAL_CHILDREN: usize = 4;
const WIDE_RESULT: usize = 64_000;
/// 被接纳的 child 持有 1.5s，排在后面的 emit 必然越过 1s admission deadline。
const WIDE_HOLD: Duration = Duration::from_millis(1_500);
const ROOT_RESULT: usize = 512;
const WORKERS: usize = 16;

enum End {
    Done,
    Capacity,
    Timeout,
}

#[derive(Clone, Copy)]
struct Limits {
    children: u32,
    in_flight: usize,
}

/// 偶数轮打默认服务的 per-root 层：恰好 1024 个 child、多一个 child、per-root 字节耗尽；奇数轮打全局 child 结果预算。
pub(in crate::drivers) async fn graph_children(window: Duration) -> Result<Report, String> {
    let settings = super::settings();
    let limits = Limits {
        children: u32::try_from(settings.graph_per_root_children)
            .map_err(|error| error.to_string())?,
        in_flight: settings.graph_per_root_in_flight,
    };
    let p99_limit = super::p99_limit(&settings) + WIDE_HOLD;
    let per_root = super::start(settings.clone())?;
    let mut global_settings = settings;
    global_settings.graph_child_result_bytes = GLOBAL_CHILDREN * WIDE_RESULT;
    let global = super::start(global_settings)?;
    let options = TaskOptions::new(ROOT_RESULT).map_err(|error| error.to_string())?;
    let heavy = Arc::new(tokio::sync::Semaphore::new(1));
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let (per_root, global, options) = (per_root.clone(), global.clone(), options.clone());
        move || -> LoadFuture {
            let n = turn.fetch_add(1, Ordering::Relaxed);
            let (per_root, global, options, heavy) = (
                per_root.clone(),
                global.clone(),
                options.clone(),
                heavy.clone(),
            );
            Box::pin(async move {
                if n % 2 == 1 {
                    return spread(&global, options).await;
                }
                match (n / 2) % 3 {
                    0 => match heavy.try_acquire_owned() {
                        Ok(_permit) => heavy_root(&per_root, n, limits, options).await,
                        Err(_) => fanout(&per_root, n, limits.children, limits, options).await,
                    },
                    1 => fanout(&per_root, n, limits.children + 1, limits, options).await,
                    _ => fanout(&per_root, n, limits.children, limits, options).await,
                }
            })
        }
    };
    let probe = {
        let (per_root, global) = (per_root.clone(), global.clone());
        async move {
            let small = Fanout {
                root: u64::MAX,
                children: 4,
            };
            if !matches!(
                run_root(&per_root, small, options.clone()).await?,
                End::Done
            ) {
                return Err("a four-child root did not complete after the load".into());
            }
            match run_root(&global, Spread { hold_ms: 1 }, options).await? {
                End::Done => Ok(()),
                _ => Err("a one-child root did not complete after the load".into()),
            }
        }
    };
    let plan = Plan {
        concurrency: WORKERS,
        p99_limit,
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    super::finish(&[&per_root, &global], report).await
}

async fn fanout(
    service: &TaskService,
    root: u64,
    children: u32,
    limits: Limits,
    options: TaskOptions,
) -> Result<Outcome, String> {
    let gauge = tasks::track(root);
    let end = run_root(service, Fanout { root, children }, options).await;
    tasks::untrack(root);
    check_in_flight(gauge.peak(), limits)?;
    match (end?, children <= limits.children) {
        (End::Done, true) => Ok(Outcome::Accepted),
        (End::Timeout, _) | (End::Capacity, false) => Ok(Outcome::Rejected),
        (End::Done, false) => Err(format!(
            "a root admitted {children} children, the per-root limit is {}",
            limits.children
        )),
        (End::Capacity, true) => Err(format!("a root of exactly {children} children was refused")),
    }
}

async fn heavy_root(
    service: &TaskService,
    root: u64,
    limits: Limits,
    options: TaskOptions,
) -> Result<Outcome, String> {
    let gauge = tasks::track(root);
    let heavy = Heavy {
        root,
        children: limits.children,
    };
    let end = run_root(service, heavy, options).await;
    tasks::untrack(root);
    check_in_flight(gauge.peak(), limits)?;
    match end? {
        End::Timeout => Ok(Outcome::Rejected),
        End::Done | End::Capacity => {
            Err("per-root graph bytes did not hold the root until its admission deadline".into())
        }
    }
}

async fn spread(service: &TaskService, options: TaskOptions) -> Result<Outcome, String> {
    let root = Spread {
        hold_ms: WIDE_HOLD.as_millis() as u64,
    };
    match run_root(service, root, options).await? {
        End::Done => Ok(Outcome::Accepted),
        End::Timeout => Ok(Outcome::Rejected),
        End::Capacity => Err("a child within every graph budget was refused".into()),
    }
}

fn check_in_flight(peak: usize, limits: Limits) -> Result<(), String> {
    if peak > limits.in_flight {
        return Err(format!(
            "a root ran {peak} children at once, per-root in-flight is {}",
            limits.in_flight
        ));
    }
    Ok(())
}

/// mapper 把 `MapEmitError` 原样作为失败文本返回，只有容量与 admission 超时两类算有界拒绝。
async fn run_root<T>(service: &TaskService, root: T, options: TaskOptions) -> Result<End, String>
where
    T: TaskSpec<Error = String>,
    T::Output: Debug,
{
    let handle = service
        .submit(root, InstanceTrigger::Now, options)
        .await
        .map_err(|error| format!("root submit: {error}"))?;
    let outcome = handle
        .result()
        .await
        .map_err(|error| format!("root result: {error}"))?;
    let capacity = MapEmitError::Capacity.to_string();
    let timeout = MapEmitError::AdmissionTimeout.to_string();
    match outcome.as_ref() {
        TaskOutcome::Succeeded(_) => Ok(End::Done),
        TaskOutcome::Failed(TaskFailure::Map(message)) if *message == capacity => Ok(End::Capacity),
        TaskOutcome::Failed(TaskFailure::Map(message)) if *message == timeout => Ok(End::Timeout),
        other => Err(format!("root ended {other:?}")),
    }
}
