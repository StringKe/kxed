use super::health::{probe, POOL_CONNECTIONS, POOL_CONNECTION_LIMIT};
use super::query_metrics::{kind, QUERY_DURATION};
use crate::seaorm::{DatabaseConfig, SeaOrmPlugin};
use kxed_core::plugin::PluginManager;
use kxed_core::testing::{EVENT_LIMIT, UNTESTED_DEADLINE};
use kxed_core::{ConfigLoader, ConfigRepository};
use metrics::{
    Counter, Gauge, Histogram, HistogramFn, Key, KeyName, Metadata, Recorder, SharedString, Unit,
};
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement,
    TransactionTrait,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Samples(Mutex<Vec<f64>>);

impl HistogramFn for Samples {
    fn record(&self, value: f64) {
        self.0.lock().unwrap().push(value);
    }
}

/// 按 `name{label=value}` 记下直方图样本与 gauge 的本地 recorder；只对安装它的线程生效，测试用 current-thread runtime。
#[derive(Default)]
struct Observed {
    histograms: Mutex<BTreeMap<String, Arc<Samples>>>,
    gauges: Mutex<BTreeMap<String, Arc<AtomicU64>>>,
}

impl Observed {
    fn samples(&self, kind: &str, outcome: &str) -> usize {
        let series = format!("{QUERY_DURATION}{{operation={kind},outcome={outcome}}}");
        let histograms = self.histograms.lock().unwrap();
        histograms
            .get(&series)
            .map_or(0, |samples| samples.0.lock().unwrap().len())
    }

    fn all_samples(&self) -> Vec<f64> {
        let histograms = self.histograms.lock().unwrap();
        histograms
            .values()
            .flat_map(|samples| samples.0.lock().unwrap().clone())
            .collect()
    }

    fn gauge(&self, series: &str) -> Option<f64> {
        let gauges = self.gauges.lock().unwrap();
        gauges
            .get(series)
            .map(|value| f64::from_bits(value.load(Ordering::Relaxed)))
    }

    fn pool(&self, state: &str) -> Option<f64> {
        self.gauge(&format!("{POOL_CONNECTIONS}{{state={state}}}"))
    }

    fn pool_max(&self) -> Option<f64> {
        self.gauge(&format!("{POOL_CONNECTION_LIMIT}{{}}"))
    }
}

fn series(key: &Key) -> String {
    let labels: Vec<String> = key
        .labels()
        .map(|label| format!("{}={}", label.key(), label.value()))
        .collect();
    format!("{}{{{}}}", key.name(), labels.join(","))
}

impl Recorder for Observed {
    fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

    fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

    fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

    fn register_counter(&self, _: &Key, _: &Metadata<'_>) -> Counter {
        Counter::noop()
    }

    fn register_gauge(&self, key: &Key, _: &Metadata<'_>) -> Gauge {
        let mut gauges = self.gauges.lock().unwrap();
        Gauge::from_arc(gauges.entry(series(key)).or_default().clone())
    }

    fn register_histogram(&self, key: &Key, _: &Metadata<'_>) -> Histogram {
        let mut histograms = self.histograms.lock().unwrap();
        Histogram::from_arc(histograms.entry(series(key)).or_default().clone())
    }
}

fn repository() -> ConfigRepository {
    ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .load()
        .unwrap()
}

fn sql(text: &str) -> Statement {
    Statement::from_string(DbBackend::Sqlite, text)
}

#[test]
fn the_query_metric_kind_is_a_fixed_label_set() {
    for (statement, expected) in [
        ("SELECT 1", "select"),
        ("  \n\tselect id from notes", "select"),
        ("INSERT INTO notes VALUES (?)", "insert"),
        ("Update notes SET body = ?", "update"),
        ("DELETE FROM notes", "delete"),
        ("WITH c AS (SELECT 1) SELECT * FROM c", "other"),
        ("CREATE TABLE notes (id INTEGER)", "other"),
        ("SELECTED", "other"),
        ("(SELECT 1)", "other"),
        ("", "other"),
    ] {
        assert_eq!(kind(statement), expected, "{statement:?}");
    }
}

/// `DatabaseConfig::connect` 建出的连接及其 clone 都记直方图，label 只有语句类别与成败。
#[tokio::test]
async fn the_query_metric_counts_statements_by_kind_and_outcome() {
    let observed = Observed::default();
    let _guard = metrics::set_default_local_recorder(&observed);
    let config = repository().config::<DatabaseConfig>().unwrap();
    let db = config.connect().await.unwrap();

    db.execute_raw(sql(
        "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL)",
    ))
    .await
    .unwrap();
    let insert = Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "INSERT INTO notes (id, body) VALUES (?, ?)",
        [1_i64.into(), "bound-parameter-value".into()],
    );
    db.execute_raw(insert).await.unwrap();
    db.execute_raw(sql("UPDATE notes SET body = 'changed'"))
        .await
        .unwrap();
    db.query_one_raw(sql("SELECT body FROM notes"))
        .await
        .unwrap();
    db.clone()
        .query_all_raw(sql("SELECT id FROM notes"))
        .await
        .unwrap();
    db.execute_raw(sql("DELETE FROM notes")).await.unwrap();
    db.query_one_raw(sql("SELECT body FROM missing_table"))
        .await
        .expect_err("the table does not exist");

    assert_eq!(observed.samples("other", "ok"), 1);
    assert_eq!(observed.samples("insert", "ok"), 1);
    assert_eq!(observed.samples("update", "ok"), 1);
    assert_eq!(observed.samples("select", "ok"), 2);
    assert_eq!(observed.samples("delete", "ok"), 1);
    assert_eq!(observed.samples("select", "error"), 1);
    let series: Vec<String> = observed
        .histograms
        .lock()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert!(
        series
            .iter()
            .all(|name| !name.contains("notes") && !name.contains("bound-parameter-value")),
        "SQL text and parameters must stay out of the labels: {series:?}"
    );
    let limit = EVENT_LIMIT.as_secs_f64();
    assert!(
        observed
            .all_samples()
            .iter()
            .all(|seconds| (0.0..limit).contains(seconds)),
        "samples are seconds"
    );
    db.close().await.unwrap();
}

/// plugin 发布到 state 的连接是建连后的 clone，同样带着回调。
#[tokio::test]
async fn the_query_metric_follows_the_connection_published_by_the_plugin() {
    let observed = Observed::default();
    let _guard = metrics::set_default_local_recorder(&observed);
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository()).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let db = manager.app_state().require::<DatabaseConnection>().unwrap();

    let before = observed.samples("select", "ok");
    db.query_one_raw(sql("SELECT 1")).await.unwrap();
    assert_eq!(observed.samples("select", "ok"), before + 1);
    manager.shutdown().await.unwrap();
}

async fn probed(
    observed: &Observed,
    connection: &DatabaseConnection,
    fallback: &DatabaseConnection,
    in_use: f64,
) {
    let settled = async {
        loop {
            let answered = probe(connection, fallback, UNTESTED_DEADLINE, false).await;
            assert!(answered.is_ok(), "the probe answers");
            let idle = observed.pool("idle").unwrap_or_default();
            if observed.pool("in_use") == Some(in_use) && idle >= 1.0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(EVENT_LIMIT, settled)
        .await
        .unwrap_or_else(|_| {
            panic!(
                "pool gauge stayed at in_use={:?} idle={:?}",
                observed.pool("in_use"),
                observed.pool("idle")
            )
        });
}

/// 探测在自己取连接之前读数：业务占着 N 条连接时 `in_use` 是 N，归还后回到 0。
#[tokio::test]
async fn the_pool_gauge_reports_connections_held_by_business_code() {
    let observed = Observed::default();
    let _guard = metrics::set_default_local_recorder(&observed);
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(5).min_connections(0);
    let connection = Database::connect(options).await.unwrap();
    let fallback = Database::connect("sqlite::memory:").await.unwrap();
    assert_eq!(
        observed.pool("in_use"),
        None,
        "nothing is exported unprobed"
    );

    let held = [
        connection.begin().await.unwrap(),
        connection.begin().await.unwrap(),
    ];
    let answered = probe(&connection, &fallback, UNTESTED_DEADLINE, false).await;
    assert!(answered.is_ok(), "the probe answers");
    assert_eq!(observed.pool("in_use"), Some(2.0));
    assert_eq!(observed.pool("idle"), Some(0.0));
    assert_eq!(observed.pool_max(), Some(5.0));

    // 探测自己取的连接归还后空闲；归还检查期间池可能另建连接，空闲数不固定，业务占用仍是两条。
    probed(&observed, &connection, &fallback, 2.0).await;
    drop(held);
    probed(&observed, &connection, &fallback, 0.0).await;
    assert_eq!(observed.pool_max(), Some(5.0));
}
