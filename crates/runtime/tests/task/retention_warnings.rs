//! 独立 binary：这里的重试声明没有 `dead_letter`，进注册表后同一 binary 里的每次预检与启动都会为它写 warn。

#![cfg(feature = "task-sqlite")]

use kxed_core::audit::ActorIdKind;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppErr, ConfigLoader};
use kxed_runtime::task::storage::{SqlTaskStore, TaskStore};
use kxed_runtime::task::{task, NormalTask, TaskCtx, TaskPlugin, TaskSettings};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

#[derive(Clone, Default)]
struct Warnings(Arc<Mutex<Vec<String>>>);

impl Warnings {
    fn unretained(&self) -> usize {
        let prefix = "these Tasks declare retry without dead_letter";
        let warnings = std::mem::take(&mut *self.0.lock().unwrap());
        warnings
            .iter()
            .filter(|message| message.starts_with(prefix))
            .count()
    }
}

struct Message(String);

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

impl Subscriber for Warnings {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == Level::WARN && metadata.target() == "kxed_runtime::task::registration"
    }

    fn event(&self, event: &Event<'_>) {
        let mut message = Message(String::new());
        event.record(&mut message);
        self.0.lock().unwrap().push(message.0);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

#[derive(Serialize, Deserialize)]
struct Reminder;

#[task(name = "test.retention.reminder", retry = "at_least_once")]
impl NormalTask for Reminder {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

/// 启动在 build 之前重跑预检：warn 只在预检里写，`config check` 与一次启动各得到一条。
#[tokio::test]
async fn registration_warnings_are_written_once_per_check_and_once_per_start() {
    let warnings = Warnings::default();
    tracing::subscriber::set_global_default(warnings.clone()).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let database = sea_orm::Database::connect(url.as_str()).await.unwrap();
    SqlTaskStore::migrate(&database, ActorIdKind::BigInt)
        .await
        .unwrap();
    let store: Arc<dyn TaskStore> = Arc::new(
        SqlTaskStore::new(database, "retention", ActorIdKind::BigInt)
            .await
            .unwrap(),
    );
    let plugin = || TaskPlugin::new(TaskSettings::default()).with_storage(store.clone());

    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    plugin().check_config(&probe).unwrap();
    assert_eq!(warnings.unretained(), 1);

    let mut app = PluginHarness::new().plugin(plugin()).boot().await.unwrap();
    assert_eq!(warnings.unretained(), 1);
    app.shutdown().await.unwrap();
}
