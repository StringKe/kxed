//! 回读时单行出错：应用实现 panic 与单行解码失败只让该 key 失败，同批其他 key 照常写入。

use crate::sync::support::{settings, Fixture, POISON_TABLE};
use kxed_plugins::seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, EntityTrait, Select, TransactionTrait};
use kxed_plugins::search::sync::{SyncRegistry, SyncRelay, SyncSettings};
use kxed_plugins::search::{IndexSchema, Searchable};
use serde_json::{json, Value};
use std::sync::Arc;

pub mod row {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_search_sync_poison")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub use row::Entity as Poison;

impl Searchable for Poison {
    const INDEX: &'static str = "sync_poison";
    type Doc = Value;

    fn key(model: &row::Model) -> String {
        assert!(model.title != "bad key", "scripted key panic");
        model.id.to_string()
    }

    fn document(model: &row::Model) -> Option<Value> {
        assert!(model.title != "bad document", "scripted document panic");
        Some(json!({"id": model.id, "title": model.title}))
    }

    fn schema() -> IndexSchema {
        IndexSchema::of::<Poison>(Self::INDEX).searchable(["title"])
    }

    fn visible() -> Select<Poison> {
        Poison::find()
    }
}

/// `title` 可为 NULL，而实体声明为 `String`：NULL 行在回读时解码失败。
pub async fn create_table(fixture: &Fixture) {
    let statement = Table::create()
        .table(POISON_TABLE)
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(128).null())
        .to_owned();
    fixture.db.execute(&statement).await.unwrap();
}

pub async fn insert(fixture: &Fixture, id: i64, title: Option<&str>) {
    let transaction = fixture.db.begin().await.unwrap();
    let title = title.map_or_else(|| "NULL".to_owned(), |title| format!("'{title}'"));
    let sql = format!("INSERT INTO {POISON_TABLE} (id, title) VALUES ({id}, {title})");
    transaction.execute_unprepared(&sql).await.unwrap();
    fixture
        .search
        .record_change(&transaction, Poison::INDEX, &id.to_string())
        .await
        .unwrap();
    transaction.commit().await.unwrap();
}

fn relay(fixture: &Fixture, max_attempts: u32) -> SyncRelay<crate::sync::engine::FaultEngine> {
    let settings = SyncSettings {
        max_attempts,
        ..settings()
    };
    let registry = Arc::new(SyncRegistry::new().register::<Poison>());
    SyncRelay::new(fixture.handle(settings), registry)
}

async fn indexed(fixture: &Fixture) -> Vec<String> {
    fixture.engine.keys(&Poison::schema()).await
}

async fn dead_keys(fixture: &Fixture) -> Vec<(String, String)> {
    let letters = fixture
        .search
        .dead_letters(Poison::INDEX, None, 10)
        .await
        .unwrap();
    let mut keys: Vec<(String, String)> = letters
        .into_iter()
        .map(|letter| (letter.key, letter.reason))
        .collect();
    keys.sort();
    keys
}

/// `document()` 与 `key()` panic 不越过 relay：本轮正常返回，panic 的行进 dead letter，其余行照常写入。
pub async fn a_panicking_callback_dead_letters_only_its_row(fixture: &Fixture) {
    create_table(fixture).await;
    insert(fixture, 1, Some("fine")).await;
    insert(fixture, 2, Some("bad document")).await;
    insert(fixture, 3, Some("bad key")).await;
    insert(fixture, 4, Some("also fine")).await;
    let report = relay(fixture, 3).run_once().await.unwrap();
    assert_eq!((report.applied, report.dead_lettered), (2, 2));
    assert_eq!(indexed(fixture).await, ["1", "4"]);
    let letters = dead_keys(fixture).await;
    let keys: Vec<&str> = letters.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["2", "3"]);
    for (key, reason) in &letters {
        assert!(reason.contains("panicked"), "{key}: {reason}");
    }
}

/// 一行解码失败让整批语句报错时逐行重读：只有坏行消耗 attempts 并进 dead letter，同批其他行照常写入。
pub async fn an_undecodable_row_fails_alone(fixture: &Fixture) {
    create_table(fixture).await;
    insert(fixture, 1, Some("fine")).await;
    insert(fixture, 2, None).await;
    insert(fixture, 3, Some("also fine")).await;
    let report = relay(fixture, 1).run_once().await.unwrap();
    assert_eq!((report.applied, report.dead_lettered), (2, 1));
    assert_eq!(indexed(fixture).await, ["1", "3"]);
    let letters = dead_keys(fixture).await;
    let keys: Vec<&str> = letters.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["2"]);
}
