use super::{Completed, Sustained, Window};
use crate::{resources, workload};
use futures_util::stream::{FuturesUnordered, StreamExt};
use kxed::serde::{Deserialize, Serialize};
use kxed::TaskService;
use kxed_bench::resources::{capture, Sample};
use std::future::Future;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::task::JoinHandle;

pub async fn normal(service: &TaskService, window: Window) -> Result<Sustained, String> {
    sustain(window, workload::IN_FLIGHT, |sequence| {
        workload::sustained_normal(service, sequence)
    })
    .await
}

pub async fn map_reduce(service: &TaskService, window: Window) -> Result<Sustained, String> {
    sustain(window, workload::ROOTS as usize, |root| {
        workload::sustained_root(service, root)
    })
    .await
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub struct WindowSample {
    pub process: Sample,
    pub normal_succeeded: u64,
}

/// 每个进程在同一对墙钟时刻采样 CPU 与 Normal 成功数，窗口内的资源和 child 完成数才与提交端的测量窗口对齐。
pub fn cpu_window(
    service: TaskService,
    open_ms: u64,
    close_ms: u64,
) -> JoinHandle<Result<(WindowSample, WindowSample), String>> {
    tokio::spawn(async move {
        let sample = |service: &TaskService| -> Result<WindowSample, String> {
            Ok(WindowSample {
                process: capture()?,
                normal_succeeded: resources::succeeded(service, "normal")?,
            })
        };
        kxed_bench::wait_until_epoch(open_ms).await;
        let before = sample(&service)?;
        kxed_bench::wait_until_epoch(close_ms).await;
        Ok((before, sample(&service)?))
    })
}

async fn sustain<F, Fut>(
    window: Window,
    in_flight: usize,
    mut submit: F,
) -> Result<Sustained, String>
where
    F: FnMut(u64) -> Fut,
    Fut: Future<Output = Result<(u64, Vec<(u32, u64)>), String>>,
{
    let open = instant_at(window.open_ms())?;
    let close = open + Duration::from_millis(window.window_ms);
    kxed_bench::wait_until_epoch(window.start_ms).await;
    let started = Instant::now();
    let mut pending = FuturesUnordered::new();
    let mut results = Vec::new();
    let mut submitted = 0;
    let mut last = started;
    loop {
        while Instant::now() < close && pending.len() < in_flight {
            let sequence = submitted;
            submitted += 1;
            let task = submit(sequence);
            pending.push(async move {
                let begun = Instant::now();
                let outcome = task.await;
                (sequence, begun, Instant::now(), outcome)
            });
        }
        let Some((sequence, begun, observed, outcome)) = pending.next().await else {
            break;
        };
        let (value, workers) = outcome?;
        last = last.max(observed);
        results.push(Completed {
            sequence,
            value,
            workers,
            latency_micros: observed.duration_since(begun).as_micros() as u64,
            in_window: open <= observed && observed <= close,
        });
    }
    Ok(Sustained {
        warmup_seconds: open.saturating_duration_since(started).as_secs_f64(),
        window_seconds: close.duration_since(open).as_secs_f64(),
        drain_seconds: last.saturating_duration_since(close).as_secs_f64(),
        submitted,
        results,
    })
}

/// 窗口按墙钟下发，转换成单调时钟后才用于判定结果是否落在窗口内。
fn instant_at(epoch_ms: u64) -> Result<Instant, String> {
    let target = UNIX_EPOCH + Duration::from_millis(epoch_ms);
    let (now, wall) = (Instant::now(), SystemTime::now());
    target
        .duration_since(wall)
        .map(|ahead| now + ahead)
        .map_err(|_| "sustained command arrived after its measurement window opened".into())
}
