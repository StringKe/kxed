use kxed::{
    task, ChildKey, CronSchedule, MapContext, MapReduceTask, MapReport, MapTask, NormalTask,
    ReduceContext, TaskContext, TaskFuture, TaskOptions, TaskOutcome, TaskService,
};
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

mod storage;

#[task(
    mode = "normal",
    output = u32,
    error = String,
    max_input = 128,
    max_result = 128,
    kind = 63001
)]
struct FacadeTask(u32);

impl NormalTask for FacadeTask {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        Box::pin(async move { Ok(self.0 + 1) })
    }
}

#[task(
    mode = "normal",
    output = u32,
    error = String,
    max_input = 128,
    max_result = 128,
    kind = 63002
)]
struct FacadeChild(u32);

impl NormalTask for FacadeChild {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        Box::pin(async move { Ok(self.0) })
    }
}

#[task(
    mode = "map",
    child = FacadeChild,
    error = String,
    max_input = 256,
    max_result = 256,
    kind = 63003
)]
struct FacadeMap(u32);

impl MapTask for FacadeMap {
    type Child = FacadeChild;

    fn map(self, context: MapContext<Self::Child>) -> TaskFuture<'static, Result<(), Self::Error>> {
        Box::pin(async move {
            context
                .emit(ChildKey::new("one").unwrap(), FacadeChild(self.0))
                .await
                .map_err(|error| error.to_string())?;
            context.seal().await.map_err(|error| error.to_string())
        })
    }
}

#[task(
    mode = "map_reduce",
    child = FacadeChild,
    output = u32,
    error = String,
    max_input = 256,
    max_result = 256,
    kind = 63004
)]
struct FacadeReduce(u32);

impl MapReduceTask for FacadeReduce {
    type Child = FacadeChild;

    fn map<'a>(
        &'a mut self,
        context: MapContext<Self::Child>,
    ) -> TaskFuture<'a, Result<(), Self::Error>> {
        let value = self.0;
        Box::pin(async move {
            context
                .emit(ChildKey::new("one").unwrap(), FacadeChild(value))
                .await
                .map_err(|error| error.to_string())?;
            context.seal().await.map_err(|error| error.to_string())
        })
    }

    fn reduce<'a>(
        &'a mut self,
        mut context: ReduceContext<kxed::ChildOutcomeOf<Self::Child>>,
    ) -> TaskFuture<'a, Result<Self::Output, Self::Error>> {
        Box::pin(async move {
            let mut total = 0;
            while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
                if let TaskOutcome::Succeeded(value) = child.outcome.as_ref() {
                    total += *value;
                }
            }
            Ok(total)
        })
    }
}

fn options() -> TaskOptions {
    TaskOptions::new(128).unwrap()
}

async fn start_service() -> (kxed::Running, std::sync::Arc<TaskService>) {
    let running = kxed::App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().unwrap())
        .start()
        .await
        .unwrap();
    let service = running.state::<TaskService>().expect("TaskService state");
    (running, service)
}

#[tokio::test]
async fn default_assembly_installs_the_native_task_plugin() {
    let (running, service) = start_service().await;
    let handle = FacadeTask(41).submit(&service, options()).await.unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(42)
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn single_process_affine_tasks_route_to_the_local_executor() {
    let (running, service) = start_service().await;
    let (local, remote) = (
        r#"kxed_task_route_total{scope="local"}"#,
        r#"kxed_task_route_total{scope="remote"}"#,
    );
    let before = http_get(running.http, "/metrics").await.1;
    let affinity = kxed::TaskAffinity::new("rooms", "alpha").unwrap();
    let handle = FacadeTask(1)
        .submit(&service, options().with_affinity(affinity))
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(2)
    );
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
    let (running, service) = start_service().await;
    let mapped = FacadeMap(7).submit(&service, options()).await.unwrap();
    assert_eq!(
        mapped.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(MapReport {
            accepted: 1,
            succeeded: 1,
            failed: 0,
            failed_business: 0,
            failed_transport: 0,
            cancelled: 0,
            deadline_exceeded: 0,
            lost: 0,
            attempts: 1,
        })
    );
    let reduced = FacadeReduce(9).submit(&service, options()).await.unwrap();
    assert_eq!(
        reduced.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(9)
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn default_assembly_runs_at_after_and_cron() {
    let (running, service) = start_service().await;
    let at = FacadeTask(1)
        .submit_at(&service, SystemTime::now(), options())
        .await
        .unwrap();
    assert_eq!(
        at.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(2)
    );
    let after = FacadeTask(2)
        .submit_after(&service, Duration::from_millis(5), options())
        .await
        .unwrap();
    assert_eq!(
        after.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(3)
    );
    let cron = FacadeTask(3)
        .schedule_cron(
            &service,
            CronSchedule::parse("* * * * * * *").unwrap(),
            options(),
        )
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let occurrence = loop {
        let page = cron
            .occurrences(kxed::CronOccurrenceCursor::Start, 8)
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
    assert_eq!(
        occurrence.handle().result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(4)
    );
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
    "kxed_task_duration_seconds_total",
];

#[tokio::test]
async fn default_assembly_exposes_task_metrics_on_http() {
    let (running, service) = start_service().await;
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
    let handle = FacadeTask(41).submit(&service, options()).await.unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(42)
    );
    // 持久任务在存储 finish 胜出后才计终态，结果可读与计数之间允许一个提交返回的间隔。
    let after = tokio::time::timeout(std::time::Duration::from_secs(5), async {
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
