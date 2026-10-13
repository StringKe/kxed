use kxed::app::Running;
use kxed::prelude::*;
use kxed::task::{
    ChildKey, ChildOutcomeOf, CronOccurrenceCursor, MapCtx, MapReduceTask, MapReport, MapTask,
    ReduceCtx, TaskAffinity, TaskOutcome, TaskService,
};
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

mod map_events;
mod storage;

#[derive(Serialize, Deserialize)]
struct FacadeTask(u32);

#[task(max_input = 128, max_result = 128)]
impl NormalTask for FacadeTask {
    async fn run(self, _: &TaskCtx) -> Result<u32, String> {
        Ok(self.0 + 1)
    }
}

#[derive(Serialize, Deserialize)]
struct FacadeChild(u32);

#[task(max_input = 128, max_result = 128)]
impl NormalTask for FacadeChild {
    async fn run(self, _: &TaskCtx) -> Result<u32, String> {
        Ok(self.0)
    }
}

#[derive(Serialize, Deserialize)]
struct FacadeMap(u32);

#[task(max_input = 256, max_result = 256)]
impl MapTask for FacadeMap {
    type Child = FacadeChild;

    async fn map(self, context: &MapCtx<FacadeChild>) -> Result<(), String> {
        context
            .emit_child(ChildKey::new("one").unwrap(), FacadeChild(self.0))
            .await
            .map_err(|error| error.to_string())?;
        context.seal().await.map_err(|error| error.to_string())
    }
}

#[derive(Serialize, Deserialize)]
struct FacadeReduce(u32);

#[task(max_input = 256, max_result = 256)]
impl MapReduceTask for FacadeReduce {
    type Child = FacadeChild;

    async fn map(&mut self, context: &MapCtx<FacadeChild>) -> Result<(), String> {
        context
            .emit_child(ChildKey::new("one").unwrap(), FacadeChild(self.0))
            .await
            .map_err(|error| error.to_string())?;
        context.seal().await.map_err(|error| error.to_string())
    }

    async fn reduce(self, context: &ReduceCtx<ChildOutcomeOf<FacadeChild>>) -> Result<u32, String> {
        let mut total = 0;
        while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
            if let TaskOutcome::Succeeded(value) = child.outcome.as_ref() {
                total += *value;
            }
        }
        Ok(total)
    }
}

async fn start_service() -> (Running, AppCtx) {
    let running = App::new()
        .config(crate::ephemeral::config())
        .start()
        .await
        .unwrap();
    assert!(running.state::<TaskService>().is_some());
    let ctx = running.app().clone();
    (running, ctx)
}

#[tokio::test]
async fn single_process_affine_tasks_route_to_the_local_executor() {
    let (running, ctx) = start_service().await;
    let (local, remote) = (
        r#"kxed_task_route_total{scope="local"}"#,
        r#"kxed_task_route_total{scope="remote"}"#,
    );
    let before = http_get(running.http, "/metrics").await.1;
    let affinity = TaskAffinity::new("rooms", "alpha").unwrap();
    let handle = ctx.submit(FacadeTask(1)).affinity(affinity).await.unwrap();
    assert_eq!(handle.output().await.unwrap(), 2);
    let after = http_get(running.http, "/metrics").await.1;
    assert_eq!(
        metric_line(&after, local),
        metric_line(&before, local) + 1,
        "{after}"
    );
    assert_eq!(metric_line(&after, remote), 0, "{after}");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn default_assembly_runs_map_and_map_reduce() {
    let (running, ctx) = start_service().await;
    let mapped = ctx.submit(FacadeMap(7)).await.unwrap();
    assert_eq!(
        mapped.output().await.unwrap(),
        MapReport {
            accepted: 1,
            succeeded: 1,
            failed: 0,
            failed_business: 0,
            failed_transport: 0,
            cancelled: 0,
            deadline_exceeded: 0,
            lost: 0,
            attempts: 1,
        }
    );
    let reduced = ctx.submit(FacadeReduce(9)).await.unwrap();
    assert_eq!(reduced.output().await.unwrap(), 9);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn default_assembly_runs_at_after_and_cron() {
    let (running, ctx) = start_service().await;
    let at = ctx
        .submit(FacadeTask(1))
        .at(SystemTime::now())
        .await
        .unwrap();
    assert_eq!(at.output().await.unwrap(), 2);
    let after = ctx
        .submit(FacadeTask(2))
        .after(Duration::from_millis(5))
        .await
        .unwrap();
    assert_eq!(after.output().await.unwrap(), 3);
    let cron = ctx
        .schedule_cron("* * * * * * *", FacadeTask(3))
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    let occurrence = loop {
        let page = cron
            .occurrences(CronOccurrenceCursor::Start, 8)
            .await
            .unwrap();
        if let Some(item) = page.into_iter().next() {
            break item;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("Cron occurrence was not accepted");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(occurrence.handle().output().await.unwrap(), 4);
    running.shutdown().await.unwrap();
}

const TASK_METRIC_SERIES: &[&str] = &[
    "kxed_task_ready_items",
    "kxed_task_ready_bytes",
    "kxed_task_scheduled_items",
    "kxed_task_scheduled_bytes",
    "kxed_task_running",
    "kxed_task_roots",
    "kxed_task_children",
    "kxed_task_results_items",
    "kxed_task_results_bytes",
    "kxed_task_result_reserved_bytes",
    "kxed_task_cron_schedules",
    "kxed_task_cron_occurrences",
    "kxed_task_started_total",
    "kxed_task_terminal_total",
    "kxed_task_reject_total",
    "kxed_task_attempt_total",
    "kxed_task_settlement_ignored_total",
    "kxed_task_route_total",
    "kxed_task_cancel_total",
    "kxed_task_result_read_total",
    "kxed_task_cron_occurrence_total",
    "kxed_task_cron_migration_total",
    "kxed_task_remote_execute_total",
    "kxed_task_duration_seconds",
    "kxed_task_queue_wait_seconds",
    "kxed_task_storage_degraded",
    "kxed_task_unregistered_name_records",
];

#[tokio::test]
async fn default_assembly_exposes_task_metrics_on_http() {
    let (running, ctx) = start_service().await;
    let (status, before) = http_get(running.http, "/metrics").await;
    assert_eq!(status, 200);
    for series in TASK_METRIC_SERIES {
        assert!(
            before.contains(series),
            "missing {series} before submit: {before}"
        );
    }
    let started = r#"kxed_task_started_total{mode="normal",trigger="now"}"#;
    let terminal = r#"kxed_task_terminal_total{mode="normal",status="succeeded"}"#;
    let started_before = metric_line(&before, started);
    let terminal_before = metric_line(&before, terminal);
    let handle = ctx.submit(FacadeTask(41)).await.unwrap();
    assert_eq!(handle.output().await.unwrap(), 42);
    // 持久任务在存储 finish 胜出后才计终态，结果可读与计数之间允许一个提交返回的间隔。
    let after = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let (status, after) = http_get(running.http, "/metrics").await;
            assert_eq!(status, 200);
            if metric_line(&after, terminal) > terminal_before {
                return after;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("terminal counter after the stored result");
    assert_eq!(metric_line(&after, started), started_before + 1);
    assert_eq!(metric_line(&after, terminal), terminal_before + 1);
    running.shutdown().await.unwrap();
}

async fn http_get(addr: std::net::SocketAddr, path: &str) -> (u16, String) {
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("HTTP connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("HTTP request");
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .await
        .expect("HTTP response");
    let response = String::from_utf8(response).expect("HTTP UTF-8");
    let status = response
        .lines()
        .next()
        .expect("HTTP status")
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .unwrap_or_default();
    (status, body)
}

fn metric_line(body: &str, series: &str) -> u64 {
    body.lines()
        .find_map(|line| {
            let (name, value) = line.split_once(' ')?;
            (name == series).then(|| value.parse().ok()).flatten()
        })
        .unwrap_or(0)
}
