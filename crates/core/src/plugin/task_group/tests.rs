use crate::plugin::{Plugin, PluginFuture, PluginManager, PluginStart};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<Fields>>>);

impl Logs {
    fn find(&self, message: &str) -> Option<Fields> {
        let logs = self.0.lock().unwrap();
        logs.iter()
            .find(|fields| fields["message"] == message)
            .cloned()
    }
}

struct Visitor(Fields);

impl Visit for Visitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for Logs {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target() == "kxed::plugin"
    }

    fn event(&self, event: &Event<'_>) {
        let mut visitor = Visitor(Fields::new());
        visitor
            .0
            .insert("level".into(), event.metadata().level().to_string());
        event.record(&mut visitor);
        self.0.lock().unwrap().push(visitor.0);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

struct Exploding;

impl Plugin for Exploding {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.spawn("ticker", async {
                tokio::task::yield_now().await;
                panic!("ticker exploded");
            })
        })
    }
}

/// 运行期 managed task 失败只会让 readiness 变红；日志必须当场说明是哪个 plugin 的哪个 task、为什么。
#[tokio::test]
async fn a_failed_managed_task_is_logged_with_its_plugin_task_and_panic_message() {
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    let mut manager = PluginManager::new();
    manager.register(Exploding).unwrap();
    manager.boot().await.unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let event = loop {
        if let Some(event) = logs.find("plugin managed task") {
            break event;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "no managed task failure was logged"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(event["level"], "ERROR");
    assert!(event["plugin"].ends_with("Exploding"), "{event:?}");
    assert_eq!(event["task"], "ticker");
    assert_eq!(event["error"], "panicked: ticker exploded");
    let error = manager.shutdown().await.unwrap_err().to_string();
    assert!(error.contains("ticker exploded"), "{error}");
}

struct Stuck;

impl Plugin for Stuck {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.spawn("stuck-poller", async {
                loop {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
        })
    }
}

#[tokio::test]
async fn a_shutdown_timeout_names_the_managed_tasks_that_were_still_running() {
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::from_millis(100));
    manager.register(Stuck).unwrap();
    manager.boot().await.unwrap();

    manager.shutdown().await.unwrap_err();

    let event = logs
        .find("plugin managed tasks did not stop before the deadline and are aborted")
        .expect("the timeout names the unfinished tasks");
    assert_eq!(event["level"], "WARN");
    assert!(event["plugin"].ends_with("Stuck"), "{event:?}");
    assert_eq!(event["tasks"], r#"["stuck-poller"]"#);
}
