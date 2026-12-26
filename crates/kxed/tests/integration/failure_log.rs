//! 没有登记 `App::report_errors` 时，失败的 Task、Event 订阅者与 panic 各写一条 `error` 日志，带名字、编号与错误正文；同一次失败不写两条，`AppErr::internal` 的原文与 panic 文本不进这条日志。

use kxed::prelude::*;
use kxed::task::{TaskHandle, TaskSpec};
use kxed_core::testing::{CapturedLogs, EVENT_LIMIT};
use std::collections::BTreeMap;
use std::time::Duration;

const EVERY_SECOND: &str = "* * * * * * *";

#[derive(Serialize, Deserialize)]
struct FailureLogCron;

#[task(max_input = 64, max_result = 128)]
impl NormalTask for FailureLogCron {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        Err("mesh client is not ready".into())
    }
}

#[derive(Serialize, Deserialize)]
struct FailureLogInternal;

#[task(max_input = 64, max_result = 256)]
impl NormalTask for FailureLogInternal {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Err(AppErr::internal("row 7 of customer 42"))
    }
}

#[derive(Serialize, Deserialize)]
struct FailureLogPanics;

#[task(max_input = 64, max_result = 128, retry = "none")]
impl NormalTask for FailureLogPanics {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        panic!("payload of customer 42");
    }
}

#[event]
struct FailureLogEvent {
    order: u32,
}

#[on(FailureLogEvent)]
async fn refuse_order(event: FailureLogEvent) -> Result<(), AppErr> {
    Err(AppErr::new(
        StatusCode::CONFLICT,
        format!("order {} refused", event.order),
    ))
}

fn errors(logs: &CapturedLogs, name: &str) -> Vec<BTreeMap<String, String>> {
    logs.containing("")
        .into_iter()
        .filter(|fields| {
            fields["level"] == "ERROR"
                && ["name", "event_name"]
                    .iter()
                    .any(|key| fields.get(*key).is_some_and(|value| value == name))
        })
        .collect()
}

async fn logged(logs: &CapturedLogs, name: &str) -> Vec<BTreeMap<String, String>> {
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let found = errors(logs, name);
            if !found.is_empty() {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no error log for {name}"))
}

async fn settle<T: TaskSpec>(handle: &TaskHandle<T>) {
    tokio::time::timeout(EVENT_LIMIT, handle.outcome())
        .await
        .expect("task settles in time")
        .expect("task outcome");
}

#[tokio::test]
async fn a_failing_cron_task_logs_its_name_id_and_error() {
    let (logs, _guard) = CapturedLogs::install();
    let running = App::new()
        .config(crate::ephemeral::config())
        .cron(EVERY_SECOND, FailureLogCron)
        .start()
        .await
        .expect("start");
    let name = <FailureLogCron as TaskSpec>::NAME;
    logged(&logs, name).await;
    running.shutdown().await.expect("shutdown");

    let failed = errors(&logs, name);
    let mut ids: Vec<_> = failed.iter().map(|fields| &fields["task_id"]).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), failed.len(), "one line per run: {failed:?}");
    for fields in &failed {
        assert_eq!(fields["status"], "failed", "{fields:?}");
        assert_eq!(fields["error"], "Task failed: mesh client is not ready");
    }
}

#[tokio::test]
async fn a_failure_is_logged_once_and_hidden_text_stays_hidden() {
    let (logs, _guard) = CapturedLogs::install();
    let running = App::new()
        .config(crate::ephemeral::config())
        .start()
        .await
        .expect("start");

    let internal = running.submit(FailureLogInternal).await.expect("submit");
    settle(&internal).await;
    let panicked = running.submit(FailureLogPanics).await.expect("submit");
    settle(&panicked).await;
    running
        .emit(FailureLogEvent { order: 3 })
        .await
        .expect("emit");
    logged(&logs, "FailureLogEvent").await;
    logged(&logs, <FailureLogInternal as TaskSpec>::NAME).await;
    running.shutdown().await.expect("shutdown");

    let internal_lines = errors(&logs, <FailureLogInternal as TaskSpec>::NAME);
    assert_eq!(internal_lines.len(), 1, "{internal_lines:?}");
    assert_eq!(internal_lines[0]["task_id"], internal.id().to_string());
    assert_eq!(internal_lines[0]["error"], "Task failed: internal error");

    let panic_lines = errors(&logs, <FailureLogPanics as TaskSpec>::NAME);
    assert_eq!(panic_lines.len(), 1, "{panic_lines:?}");
    assert_eq!(panic_lines[0]["task_id"], panicked.id().to_string());
    assert!(panic_lines[0]["location"].contains("failure_log.rs"));
    assert!(!format!("{panic_lines:?}").contains("customer 42"));

    let event_lines = errors(&logs, "FailureLogEvent");
    assert_eq!(event_lines.len(), 1, "{event_lines:?}");
    assert_eq!(event_lines[0]["error"], "order 3 refused");
}

#[tokio::test]
async fn a_registered_reporter_replaces_the_default_task_log() {
    let (logs, _guard) = CapturedLogs::install();
    let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
    let running = App::new()
        .config(crate::ephemeral::config())
        .report_errors(move |event: &kxed::report::ErrorEvent| {
            let _ = sender.send(event.clone());
        })
        .start()
        .await
        .expect("start");
    let _handle = running.submit(FailureLogInternal).await.expect("submit");
    tokio::time::timeout(EVENT_LIMIT, events.recv())
        .await
        .expect("error event in time")
        .expect("reporter channel open");
    running.shutdown().await.expect("shutdown");
    let lines = errors(&logs, <FailureLogInternal as TaskSpec>::NAME);
    assert!(lines.is_empty(), "{lines:?}");
}
