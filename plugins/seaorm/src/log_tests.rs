use super::*;
use kxed_core::plugin::PluginManager;
use kxed_core::ConfigLoader;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

type Entry = (Level, BTreeMap<String, String>);

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<Entry>>>);

impl Logs {
    fn matching(&self, message: &str) -> Vec<Entry> {
        let entries = self.0.lock().unwrap();
        entries
            .iter()
            .filter(|(_, fields)| fields.get("message").map(String::as_str) == Some(message))
            .cloned()
            .collect()
    }

    fn find(&self, message: &str) -> Option<Entry> {
        self.matching(message).into_iter().next()
    }

    fn count(&self, message: &str) -> usize {
        self.matching(message).len()
    }
}

#[derive(Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for Logs {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_plugin_seaorm")
    }

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let entry = (*event.metadata().level(), fields.0);
        self.0.lock().unwrap().push(entry);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn manager(loader: ConfigLoader) -> PluginManager {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(loader.load().unwrap())
        .unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager
}

/// 启动失败只返回稳定类别，驱动给出的错误码必须进日志，连接串不能进日志。
#[tokio::test]
async fn connection_failures_log_the_driver_cause_without_the_url() {
    let logs = Logs::default();
    let _guard = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("missing").join("secret.db");
    let url = format!("sqlite:{}?mode=ro", path.display());
    let mut manager = manager(
        ConfigLoader::testing()
            .with_override("database.url", url)
            .unwrap(),
    );

    let error = manager.boot().await.expect_err("boot must fail");
    assert!(error.to_string().contains("database connection failed"));
    let (level, fields) = logs.find("database connection failed").expect("no log");
    assert_eq!(level, Level::WARN);
    assert_eq!(fields["kind"], "database");
    assert_eq!(fields["code"], "14");
    assert!(fields.values().all(|value| !value.contains("secret")));
}

/// 探测降级时写一条带原因的日志，恢复前不重复。
#[tokio::test]
async fn degraded_probes_log_the_cause_once() {
    let logs = Logs::default();
    let _guard = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let mut manager = manager(
        ConfigLoader::testing()
            .with_override("database.url", "sqlite::memory:")
            .unwrap()
            .with_override("database.health_check_interval_secs", 1)
            .unwrap()
            .with_override("database.health_failure_threshold", 1)
            .unwrap(),
    );
    manager.boot().await.unwrap();
    let connection = manager.app_state().require::<DatabaseConnection>().unwrap();
    connection.close_by_ref().await.unwrap();

    let message = "database health check failed; readiness degraded";
    for _ in 0..60 {
        if logs.find(message).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (level, fields) = logs.find(message).expect("degradation was not logged");
    assert_eq!(level, Level::WARN);
    assert_eq!(fields["kind"], "pool_closed");
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert_eq!(logs.count(message), 1);
    manager.shutdown().await.unwrap();
}
