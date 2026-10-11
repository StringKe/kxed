//! `supervise()` 与启动档命令启动失败时先写一条 `startup failed` error 日志：stderr 只有一行原因，
//! JSON 日志的采集方靠这条事件看到失败原因。

use kxed::App;
use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

#[derive(Clone, Debug)]
struct Captured {
    target: String,
    level: Level,
    fields: HashMap<String, String>,
}

#[derive(Clone, Default)]
struct Capture {
    events: Arc<Mutex<Vec<Captured>>>,
}

impl Capture {
    fn startup_failed(&self) -> Vec<Captured> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| {
                event.fields.get("message").map(String::as_str) == Some("startup failed")
            })
            .cloned()
            .collect()
    }
}

impl Subscriber for Capture {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = HashMap::new();
        event.record(&mut Fields(&mut fields));
        self.events.lock().unwrap().push(Captured {
            target: event.metadata().target().to_string(),
            level: *event.metadata().level(),
            fields,
        });
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

struct Fields<'a>(&'a mut HashMap<String, String>);

impl Visit for Fields<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_string(), value.to_string());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0
            .insert(field.name().to_string(), format!("{value:?}"));
    }
}

/// 拼错的 namespace 让 `start` 在加载配置时失败；不安装进程日志，捕获只靠线程局部的 default subscriber。
fn failing_app() -> App {
    let loader = crate::ephemeral::config()
        .with_override("servr.http.bind", "127.0.0.1:1")
        .unwrap();
    App::new().config(loader).without_logging()
}

fn assert_logged(capture: &Capture, returned: &str) {
    let events = capture.startup_failed();
    assert_eq!(events.len(), 1, "{events:?}");
    let event = &events[0];
    assert_eq!(event.target, "kxed::plugin");
    assert_eq!(event.level, Level::ERROR);
    let error = event.fields.get("error").expect("error field");
    assert!(error.contains("servr"), "{error}");
    assert_eq!(error, returned);
}

#[tokio::test]
async fn supervise_logs_the_startup_failure_before_returning_it() {
    let capture = Capture::default();
    let _default = tracing::subscriber::set_default(capture.clone());
    let error = match failing_app().supervise().await {
        Ok(_) => panic!("startup with a misspelled namespace must fail"),
        Err(error) => error.to_string(),
    };
    assert_logged(&capture, &error);
}

/// 启动档命令的启动失败同样先写日志，再以配置错误 78 退出并把同一条原因写到 stderr。
#[cfg(feature = "testing")]
#[tokio::test]
async fn a_boot_command_logs_the_startup_failure_before_exiting() {
    let capture = Capture::default();
    let _default = tracing::subscriber::set_default(capture.clone());
    let outcome = failing_app().call(["task", "list"]).await;
    assert_eq!(outcome.code, 78, "{outcome:?}");
    let events = capture.startup_failed();
    assert_eq!(events.len(), 1, "{events:?}");
    let error = events[0].fields.get("error").expect("error field");
    assert!(error.contains("servr"), "{error}");
    assert!(
        outcome.stderr.contains(&format!("error: {error}")),
        "{outcome:?}"
    );
}
