#![cfg(feature = "seaorm-sqlite")]

use crate::seaorm::tests::CONFIGURED_URL;
use crate::seaorm::{DatabaseConfig, SeaOrmPlugin};
use kxed_core::plugin::{Plugin, PluginManager, ProcessLocalProbe};
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{ConfigLoader, ConfigRepository};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};
use std::collections::BTreeMap;
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

const OUT_OF_RANGE: &str = "slow_statement_threshold must be 0s (off) or between 1ms and 1m";
const SLOW: &str = "slow statement: execution time exceeded alert threshold";
const RECURSIVE: &str = "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < ?) SELECT count(*), ? FROM c";

fn config(overrides: &[(&str, serde_json::Value)]) -> Result<Arc<DatabaseConfig>, String> {
    let mut loader = ConfigLoader::testing()
        .with_override("database.url", CONFIGURED_URL)
        .unwrap();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    let repository = loader.load().unwrap();
    repository
        .config::<DatabaseConfig>()
        .map_err(|error| error.to_string())
}

/// `(sqlx_logging, 普通语句级别, 慢语句级别, 慢语句阈值)`，级别是 `log::LevelFilter` 的显示名。
fn logging(config: &DatabaseConfig) -> (bool, String, String, Duration) {
    let options = config.connect_options();
    let (slow, threshold) = options.get_sqlx_slow_statements_logging_settings();
    (
        options.get_sqlx_logging(),
        options.get_sqlx_logging_level().to_string(),
        slow.to_string(),
        threshold,
    )
}

#[test]
fn slow_statement_logging_is_off_by_default_and_never_prints_fast_statements() {
    let defaults = config(&[]).unwrap();
    assert_eq!(defaults.slow_statement_threshold, Duration::ZERO);
    assert!(!logging(&defaults).0, "no statement logging by default");

    let slow_only = config(&[("database.slow_statement_threshold", "250ms".into())]).unwrap();
    assert_eq!(
        logging(&slow_only),
        (
            true,
            "OFF".to_owned(),
            "WARN".to_owned(),
            Duration::from_millis(250)
        )
    );

    let both = config(&[
        ("database.slow_statement_threshold", "2s".into()),
        ("database.slow_statement_level", "error".into()),
        ("database.sqlx_logging", true.into()),
    ])
    .unwrap();
    assert_eq!(
        logging(&both),
        (
            true,
            "INFO".to_owned(),
            "ERROR".to_owned(),
            Duration::from_secs(2)
        )
    );
}

#[test]
fn slow_statement_keys_outside_their_range_fail_closed_without_echoing_secrets() {
    for (path, value) in [
        ("database.slow_statement_threshold", "999us"),
        ("database.slow_statement_threshold", "60001ms"),
        ("database.slow_statement_threshold", "250"),
        ("database.slow_statement_level", "fatal"),
        ("database.slow_statement_level", "off"),
        ("database.slow_statement_level", "WARN"),
    ] {
        let message = config(&[(path, value.into())])
            .err()
            .unwrap_or_else(|| panic!("{path} = {value} must fail closed"));
        assert!(!message.contains("secret"), "{message}");
        if value.ends_with("us") || value.ends_with("ms") {
            assert!(message.contains(OUT_OF_RANGE), "{message}");
        }
    }
    for accepted in ["0s", "1ms", "60s"] {
        config(&[("database.slow_statement_threshold", accepted.into())])
            .unwrap_or_else(|message| panic!("{accepted}: {message}"));
    }
}

/// 文件里的取值被 `.env` 覆盖，没有被覆盖的键保留文件的取值。
#[test]
fn slow_statement_keys_follow_the_source_precedence() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("config")).unwrap();
    fs::write(
        root.path().join("config/database.toml"),
        "url = \"sqlite::memory:\"\nslow_statement_threshold = \"2s\"\nslow_statement_level = \"error\"\n",
    )
    .unwrap();
    fs::write(
        root.path().join(".env"),
        "KXED__DATABASE__SLOW_STATEMENT_THRESHOLD=250ms\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let read = |repository: ConfigRepository| {
        let config = repository.config::<DatabaseConfig>().unwrap();
        (
            config.slow_statement_threshold,
            config.slow_statement_level.as_str(),
        )
    };

    assert_eq!(
        read(loader().load().unwrap()),
        (Duration::from_secs(2), "error")
    );
    assert_eq!(
        read(loader().read_dotenv(true).load().unwrap()),
        (Duration::from_millis(250), "error")
    );
}

fn manager(repository: ConfigRepository) -> PluginManager {
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager
}

#[tokio::test]
async fn an_out_of_range_slow_statement_threshold_fails_the_config_check_and_start_alike() {
    let repository = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.slow_statement_threshold", "5m")
        .unwrap()
        .load()
        .unwrap();
    let probe = ProcessLocalProbe::new(repository.clone(), Vec::new());
    let checked = <SeaOrmPlugin as Plugin>::check_type_config(&probe)
        .expect_err("the config check rejects the threshold")
        .to_string();
    assert!(checked.contains(OUT_OF_RANGE), "{checked}");

    let error = manager(repository)
        .boot()
        .await
        .expect_err("startup rejects the threshold");
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains(OUT_OF_RANGE), "{error}");
}

type Entry = (Level, BTreeMap<String, String>);

static QUERY_LOGS: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

/// SQLite 的语句在 SQLx 的 worker 线程执行，慢语句日志也从那里发出，线程内的 scoped subscriber 收不到，所以装成进程全局默认，并且只收 `sqlx::query`。
struct QueryLogs;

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

impl Subscriber for QueryLogs {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target() == "sqlx::query"
    }

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let entry = (*event.metadata().level(), fields.0);
        QUERY_LOGS.lock().unwrap().push(entry);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn mentions(entry: &Entry, text: &str) -> bool {
    entry.1.values().any(|value| value.contains(text))
}

async fn logged(text: &'static str) -> Vec<Entry> {
    let found = async {
        loop {
            let entries = QUERY_LOGS.lock().unwrap().clone();
            if entries.iter().any(|entry| mentions(entry, text)) {
                return entries;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(EVENT_LIMIT, found)
        .await
        .unwrap_or_else(|_| panic!("no sqlx::query log mentions {text:?}"))
}

/// 阈值之上的语句写一条带 SQL 文本的日志；阈值之下的语句与绑定参数都不进日志。
#[tokio::test]
async fn a_slow_statement_is_logged_once_without_its_bound_parameters() {
    let _ = tracing::subscriber::set_global_default(QueryLogs);
    kxed_core::testing::pin_callsite_interest();
    let repository = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .with_override("database.max_connections", 1)
        .unwrap()
        .with_override("database.slow_statement_threshold", "20ms")
        .unwrap()
        .load()
        .unwrap();
    let mut manager = manager(repository);
    manager.boot().await.unwrap();
    let db = manager.app_state().require::<DatabaseConnection>().unwrap();

    db.execute_unprepared("SELECT 1 AS fast_marker")
        .await
        .unwrap();
    let slow = Statement::from_sql_and_values(
        DbBackend::Sqlite,
        RECURSIVE,
        [1_000_000_i64.into(), "bound-parameter-value".into()],
    );
    let row = db.query_one_raw(slow).await.unwrap().unwrap();
    assert_eq!(row.try_get_by_index::<i64>(0).unwrap(), 1_000_000);

    let entries = logged("WITH RECURSIVE").await;
    let slow: Vec<&Entry> = entries
        .iter()
        .filter(|entry| mentions(entry, "WITH RECURSIVE"))
        .collect();
    assert_eq!(slow.len(), 1, "{entries:?}");
    assert_eq!(slow[0].0, Level::WARN);
    assert_eq!(slow[0].1["message"], SLOW);
    assert!(slow[0].1.contains_key("elapsed_secs"), "{slow:?}");
    assert!(
        !entries
            .iter()
            .any(|entry| mentions(entry, "bound-parameter-value")),
        "bound parameters must stay out of the log: {entries:?}"
    );
    assert!(
        !entries.iter().any(|entry| mentions(entry, "fast_marker")),
        "statements below the threshold are not logged: {entries:?}"
    );
    manager.shutdown().await.unwrap();
}
