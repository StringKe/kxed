//! 执行范围的日志字段与队列等待指标：handler 里的日志带 Task 名、id 与 attempt，
//! 每次 attempt 开始执行时从记录可执行的时刻起计等待，按队列与 Task 名分组。

use crate::support::{EchoTask, FlakyTask};
use kxed_task::{NormalTask, RetryPolicy, TaskCtx, TaskMode, TaskService, TaskSettings, TaskSpec};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::future::IntoFuture;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

const PROBE_TARGET: &str = "kxed_task_telemetry_probe";

fn service() -> TaskService {
    let mut settings = TaskSettings::default();
    settings.result_ttl = Duration::from_secs(5);
    TaskService::new(settings).unwrap()
}

fn sample(service: &TaskService, prefix: &str) -> f64 {
    let metrics = service.render_metrics();
    let value = metrics.lines().find_map(|line| line.strip_prefix(prefix));
    let value = value.unwrap_or_else(|| panic!("missing `{prefix}` in metrics output:\n{metrics}"));
    value.trim().parse().unwrap()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LoggingTask;

impl TaskSpec for LoggingTask {
    type Output = u32;
    type Error = String;
    const KEY: u64 = 41_190;
    const NAME: &'static str = "test.telemetry-logging";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for LoggingTask {
    async fn run(self, context: &TaskCtx) -> Result<u32, String> {
        tracing::warn!(target: PROBE_TARGET, "inside the handler");
        Ok(context.attempt())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ReportTask;

impl TaskSpec for ReportTask {
    type Output = ();
    type Error = String;
    const KEY: u64 = 41_191;
    const NAME: &'static str = "test.telemetry-report";
    const MODE: TaskMode = TaskMode::Normal;
    const QUEUE: &'static str = "telemetry-reports";
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl NormalTask for ReportTask {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[tokio::test]
async fn handler_logs_carry_the_task_name_id_and_attempt() {
    let spans = Spans::default();
    let _scope = tracing::subscriber::set_default(spans.clone());
    kxed_core::testing::pin_callsite_interest();
    let service = service();
    service.register_normal::<LoggingTask>().unwrap();
    let handle = service.submit(LoggingTask).await.unwrap();
    assert_eq!(handle.output().await.unwrap(), 0);
    service.shutdown().await.unwrap();
    let captured = spans.captured();
    let [fields] = captured.as_slice() else {
        panic!("expected one handler log line, got {captured:?}");
    };
    assert_eq!(fields["task"], LoggingTask::NAME);
    assert_eq!(fields["task_id"], handle.id().to_string());
    assert_eq!(fields["attempt"], "0");
}

/// 请求里提交的 Task 在执行时的日志带那次请求的 request id，请求外提交的不带。
#[tokio::test]
async fn handler_logs_carry_the_submitting_request_id() {
    let spans = Spans::default();
    let _scope = tracing::subscriber::set_default(spans.clone());
    kxed_core::testing::pin_callsite_interest();
    let service = service();
    service.register_normal::<LoggingTask>().unwrap();
    let request = kxed_core::RequestContext::new("req-42", Default::default());
    let submit = service.submit(LoggingTask).into_future();
    let handle = kxed_core::audit::within_request(request, submit)
        .await
        .unwrap();
    handle.output().await.unwrap();
    let outside = service.submit(LoggingTask).await.unwrap();
    outside.output().await.unwrap();
    service.shutdown().await.unwrap();
    let captured = spans.captured();
    let [inside, outside] = captured.as_slice() else {
        panic!("expected two handler log lines, got {captured:?}");
    };
    assert_eq!(inside["request_id"], "req-42");
    assert!(!outside.contains_key("request_id"), "{outside:?}");
}

/// 持久记录把 request id 存在信封里，领取执行时日志同样带上。
#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn a_claimed_record_logs_the_submitting_request_id() {
    let spans = Spans::default();
    let _scope = tracing::subscriber::set_default(spans.clone());
    kxed_core::testing::pin_callsite_interest();
    let durable = crate::support::durable::durable().await;
    let service = &durable.service;
    service.register_normal::<LoggingTask>().unwrap();
    let request = kxed_core::RequestContext::new("req-durable", Default::default());
    let submit = service.submit(LoggingTask).max_result(64).into_future();
    let handle = kxed_core::audit::within_request(request, submit)
        .await
        .unwrap();
    crate::support::durable::settled(&handle).await.unwrap();
    service.shutdown().await.unwrap();
    let captured = spans.captured();
    let [fields] = captured.as_slice() else {
        panic!("expected one handler log line, got {captured:?}");
    };
    assert_eq!(fields["request_id"], "req-durable");
}

#[tokio::test]
async fn each_started_attempt_records_its_wait_by_queue_and_name() {
    let service = service();
    service.register_normal::<EchoTask>().unwrap();
    service.register_normal::<ReportTask>().unwrap();
    let echo = service
        .submit(EchoTask(vec![1]))
        .max_result(64)
        .await
        .unwrap();
    echo.output().await.unwrap();
    let report = service.submit(ReportTask).await.unwrap();
    report.output().await.unwrap();
    service.shutdown().await.unwrap();
    let echo_wait = "kxed_task_queue_wait_seconds_count{queue=\"default\",name=\"test.echo\"} ";
    assert_eq!(sample(&service, echo_wait), 1.0);
    let report_wait = "kxed_task_queue_wait_seconds_count{queue=\"telemetry-reports\",name=\"test.telemetry-report\"} ";
    assert_eq!(sample(&service, report_wait), 1.0);
    let duration = "kxed_task_duration_seconds_count{mode=\"normal\",status=\"succeeded\",name=\"test.telemetry-report\"} ";
    assert_eq!(sample(&service, duration), 1.0);
}

/// 延迟一分钟的任务到期即执行，等待落在最小的桶里：等待从到期时刻算起，不含提交时声明的延迟。
#[tokio::test(start_paused = true)]
async fn a_delayed_task_waits_from_its_due_time() {
    let service = service();
    service.register_normal::<EchoTask>().unwrap();
    let handle = service
        .submit(EchoTask(vec![2]))
        .max_result(64)
        .after(Duration::from_secs(60))
        .await
        .unwrap();
    handle.output().await.unwrap();
    let series = "queue=\"default\",name=\"test.echo\"";
    let fastest = format!("kxed_task_queue_wait_seconds_bucket{{{series},le=\"0.005\"}} ");
    assert_eq!(sample(&service, &fastest), 1.0);
    service.shutdown().await.unwrap();
}

/// 第二次 attempt 的等待从重试到期时刻算起，不含第一次 attempt 与退避的一分钟。
#[tokio::test(start_paused = true)]
async fn a_retried_attempt_waits_from_its_retry_due_time() {
    let service = service();
    service.register_normal::<FlakyTask>().unwrap();
    let retry = RetryPolicy::fixed(2, Duration::from_secs(60)).idempotent();
    let handle = service
        .submit(FlakyTask { fail_before: 1 })
        .max_result(64)
        .retry(retry)
        .await
        .unwrap();
    assert_eq!(handle.output().await.unwrap(), 1);
    let series = "queue=\"default\",name=\"test.flaky\"";
    let count = format!("kxed_task_queue_wait_seconds_count{{{series}}} ");
    assert_eq!(sample(&service, &count), 2.0);
    let fastest = format!("kxed_task_queue_wait_seconds_bucket{{{series},le=\"0.005\"}} ");
    assert_eq!(sample(&service, &fastest), 2.0);
    service.shutdown().await.unwrap();
}

type Fields = BTreeMap<String, String>;

/// 记下每个 span 的字段与父子关系；事件发生时合并当前 span 链上的字段，只收探针 target 的事件。
#[derive(Clone, Default)]
struct Spans(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    next: u64,
    spans: HashMap<u64, (Option<u64>, Fields)>,
    stack: Vec<u64>,
    captured: Vec<Fields>,
}

impl Spans {
    fn captured(&self) -> Vec<Fields> {
        std::mem::take(&mut self.0.lock().unwrap().captured)
    }
}

struct Collect<'a>(&'a mut Fields);

impl Visit for Collect<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for Spans {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let mut state = self.0.lock().unwrap();
        state.next += 1;
        let id = state.next;
        let parent = match attributes.parent() {
            Some(parent) => Some(parent.into_u64()),
            None if attributes.is_contextual() => state.stack.last().copied(),
            None => None,
        };
        let mut fields = Fields::new();
        attributes.record(&mut Collect(&mut fields));
        state.spans.insert(id, (parent, fields));
        Id::from_u64(id)
    }

    fn record(&self, id: &Id, values: &Record<'_>) {
        let mut state = self.0.lock().unwrap();
        if let Some((_, fields)) = state.spans.get_mut(&id.into_u64()) {
            values.record(&mut Collect(fields));
        }
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        if event.metadata().target() != PROBE_TARGET {
            return;
        }
        let mut state = self.0.lock().unwrap();
        let mut merged = Fields::new();
        let mut current = state.stack.last().copied();
        while let Some(id) = current {
            let Some((parent, fields)) = state.spans.get(&id) else {
                break;
            };
            for (name, value) in fields {
                merged.entry(name.clone()).or_insert_with(|| value.clone());
            }
            current = *parent;
        }
        state.captured.push(merged);
    }

    fn enter(&self, id: &Id) {
        self.0.lock().unwrap().stack.push(id.into_u64());
    }

    fn exit(&self, id: &Id) {
        let mut state = self.0.lock().unwrap();
        if let Some(position) = state
            .stack
            .iter()
            .rposition(|entered| *entered == id.into_u64())
        {
            state.stack.remove(position);
        }
    }
}
