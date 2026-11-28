#![cfg(feature = "seaorm-sqlite")]

use crate::seaorm::DatabaseConfig;
use kxed_core::ConfigLoader;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

/// 收下 `query_metrics` 模块的事件，每条按字段名记成文本；回调在执行语句的任务里调用，线程内的 subscriber 收得到。
#[derive(Clone, Default)]
struct StatementEvents(Arc<Mutex<Vec<BTreeMap<String, String>>>>);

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

impl Subscriber for StatementEvents {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target() == "kxed_plugins::seaorm::query_metrics"
    }

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        self.0.lock().unwrap().push(fields.0);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn sql(text: &str) -> Statement {
    Statement::from_string(DbBackend::Sqlite, text)
}

/// 每条语句一条 TRACE：占位符形式的 SQL、带小数的毫秒耗时与成败，绑定参数不出现。
#[tokio::test]
async fn every_statement_is_traced_with_its_sql_text_but_not_its_parameters() {
    let events = StatementEvents::default();
    let _subscriber = tracing::subscriber::set_default(events.clone());
    kxed_core::testing::pin_callsite_interest();
    let repository = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap()
        .load()
        .unwrap();
    let config = repository.config::<DatabaseConfig>().unwrap();
    let db = config.connect().await.unwrap();
    let create = sql("CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT)");
    db.execute_raw(create).await.unwrap();
    let insert = Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "INSERT INTO notes (id, body) VALUES (?, ?)",
        [1_i64.into(), "bound-parameter-value".into()],
    );
    db.execute_raw(insert).await.unwrap();
    let missing = db
        .query_one_raw(sql("SELECT body FROM missing_table"))
        .await;
    missing.expect_err("the table does not exist");
    db.close().await.unwrap();

    let traced = events.0.lock().unwrap().clone();
    let insert = traced
        .iter()
        .find(|fields| fields["sql"].starts_with("INSERT"))
        .expect("the insert is traced");
    assert_eq!(insert["sql"], "INSERT INTO notes (id, body) VALUES (?, ?)");
    assert_eq!(insert["failed"], "false");
    assert_eq!(insert["backend"], "sqlite");
    assert!(insert["elapsed_ms"].parse::<f64>().is_ok(), "{insert:?}");
    let missing = traced
        .iter()
        .find(|fields| fields["sql"].contains("missing_table"));
    assert_eq!(missing.expect("the failure is traced")["failed"], "true");
    let leaked = traced
        .iter()
        .flat_map(|fields| fields.values())
        .any(|value| value.contains("bound-parameter-value"));
    assert!(!leaked, "{traced:?}");
}
