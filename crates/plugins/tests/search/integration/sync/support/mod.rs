mod triggers;
pub use triggers::{drop_outbox_trigger, install_outbox_trigger, OutboxFault};

use crate::sync::engine::FaultEngine;
use kxed_plugins::seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugins::seaorm::sea_orm::sqlx::{
    self, sqlite::SqliteConnectOptions, Connection, SqliteConnection,
};
use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectOptions, ConnectionTrait, Database,
    DatabaseConnection, EntityTrait, Select, Statement, TransactionTrait,
};
use kxed_plugins::search::sync::{self, SyncRegistry, SyncRelay, SyncSettings};
use kxed_plugins::search::{IndexSchema, Search, Searchable};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;

pub const TABLE: &str = "kxed_search_sync_items";
pub const POISON_TABLE: &str = "kxed_search_sync_poison";

pub mod item {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_search_sync_items")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
        pub hidden: bool,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub use item::Entity as Item;

impl Searchable for Item {
    const INDEX: &'static str = "sync_items";
    type Doc = Value;

    fn key(model: &item::Model) -> String {
        model.id.to_string()
    }

    fn document(model: &item::Model) -> Option<Value> {
        (!model.hidden).then(|| json!({"id": model.id, "title": model.title}))
    }

    fn schema() -> IndexSchema {
        IndexSchema::of::<Item>(Self::INDEX)
            .searchable(["title"])
            .filterable(["id"])
    }

    fn visible() -> Select<Item> {
        Item::find()
    }
}

/// 同步测试夹具：共享数据库与 `FaultEngine` 状态，每个 relay 实例持有独立租约令牌。
pub struct Fixture {
    pub db: Arc<DatabaseConnection>,
    pub engine: FaultEngine,
    pub search: Arc<Search<FaultEngine>>,
    pub registry: Arc<SyncRegistry>,
    dir: Option<TempDir>,
}

pub fn settings() -> SyncSettings {
    SyncSettings {
        batch_size: 100,
        lease: Duration::from_secs(5),
        poll_interval: Duration::from_millis(10),
        max_backoff: Duration::from_millis(40),
        max_attempts: 3,
        import_page_size: 2,
    }
}

impl Fixture {
    pub fn relay(&self) -> SyncRelay<FaultEngine> {
        SyncRelay::new(self.search.clone(), self.registry.clone())
    }

    pub fn handle(&self, settings: SyncSettings) -> Arc<Search<FaultEngine>> {
        let search = Search::new(self.engine.clone(), self.db.clone()).with_sync_settings(settings);
        Arc::new(search)
    }

    fn file(&self) -> PathBuf {
        let dir = self
            .dir
            .as_ref()
            .expect("only the SQLite fixture has a file");
        dir.path().join("sync.db")
    }

    pub async fn busy_handle(
        &self,
        settings: SyncSettings,
        busy_timeout: Duration,
    ) -> Arc<Search<FaultEngine>> {
        let url = format!("sqlite://{}?mode=rwc", self.file().display());
        let mut options = ConnectOptions::new(url);
        options
            .max_connections(4)
            .sqlx_logging(false)
            .map_sqlx_sqlite_opts(move |sqlite| sqlite.busy_timeout(busy_timeout));
        let db = Arc::new(Database::connect(options).await.unwrap());
        Arc::new(Search::new(self.engine.clone(), db).with_sync_settings(settings))
    }

    pub async fn lock_exclusively(&self) -> SqliteConnection {
        let options = SqliteConnectOptions::new().filename(self.file());
        let mut holder = SqliteConnection::connect_with(&options).await.unwrap();
        sqlx::query("BEGIN EXCLUSIVE")
            .execute(&mut holder)
            .await
            .unwrap();
        holder
    }

    pub async fn insert(&self, id: i64, title: &str) {
        let transaction = self.db.begin().await.unwrap();
        let model = item::ActiveModel {
            id: Set(id),
            title: Set(title.to_owned()),
            hidden: Set(false),
        }
        .insert(&transaction)
        .await
        .unwrap();
        self.search
            .record::<Item>(&transaction, &model)
            .await
            .unwrap();
        transaction.commit().await.unwrap();
    }

    pub async fn update(&self, id: i64, title: &str, hidden: bool) {
        let transaction = self.db.begin().await.unwrap();
        item::ActiveModel {
            id: Set(id),
            title: Set(title.to_owned()),
            hidden: Set(hidden),
        }
        .update(&transaction)
        .await
        .unwrap();
        let key = id.to_string();
        self.search
            .record_change(&transaction, Item::INDEX, &key)
            .await
            .unwrap();
        transaction.commit().await.unwrap();
    }

    pub async fn remove(&self, id: i64) {
        let transaction = self.db.begin().await.unwrap();
        Item::delete_by_id(id).exec(&transaction).await.unwrap();
        let key = id.to_string();
        self.search
            .record_change(&transaction, Item::INDEX, &key)
            .await
            .unwrap();
        transaction.commit().await.unwrap();
    }

    pub async fn keys(&self) -> Vec<String> {
        self.engine.keys(&Item::schema()).await
    }

    pub async fn attempts(&self) -> Vec<i32> {
        let backend = self.db.get_database_backend();
        let sql = format!("SELECT attempts FROM {} ORDER BY id", sync::OUTBOX_TABLE);
        let rows = self
            .db
            .query_all_raw(Statement::from_string(backend, sql))
            .await
            .unwrap();
        rows.iter()
            .map(|row| row.try_get_by_index::<i32>(0).unwrap())
            .collect()
    }

    pub async fn held_by(&self, owner: &str) -> Vec<bool> {
        let prefix = format!("{owner}:");
        let backend = self.db.get_database_backend();
        let sql = format!("SELECT lease_owner FROM {} ORDER BY id", sync::OUTBOX_TABLE);
        let rows = self
            .db
            .query_all_raw(Statement::from_string(backend, sql))
            .await
            .unwrap();
        rows.iter()
            .map(|row| row.try_get_by_index::<Option<String>>(0).unwrap())
            .map(|token| token.is_some_and(|token| token.starts_with(&prefix)))
            .collect()
    }
}

pub async fn sqlite() -> Fixture {
    sqlite_with(true).await
}

pub async fn sqlite_rollback_journal() -> Fixture {
    sqlite_with(false).await
}

async fn sqlite_with(wal: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("sync.db").display());
    let mut options = ConnectOptions::new(url);
    options.max_connections(4).sqlx_logging(false);
    let db = Database::connect(options).await.unwrap();
    if wal {
        db.execute_unprepared("PRAGMA journal_mode=WAL")
            .await
            .unwrap();
    }
    build(Arc::new(db), Some(dir)).await
}

pub async fn shared() -> Fixture {
    let url =
        std::env::var("KXED_TEST_SEARCH_DATABASE_URL").expect("set KXED_TEST_SEARCH_DATABASE_URL");
    let mut options = ConnectOptions::new(url);
    options.max_connections(8).sqlx_logging(false);
    let db = Arc::new(Database::connect(options).await.unwrap());
    drop_tables(&db).await;
    build(db, None).await
}

async fn build(db: Arc<DatabaseConnection>, dir: Option<TempDir>) -> Fixture {
    sync::migrate(&db).await.unwrap();
    sync::migrate(&db).await.unwrap();
    let statement = Table::create()
        .table(TABLE)
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(128).not_null())
        .col(ColumnDef::new("hidden").boolean().not_null())
        .to_owned();
    db.execute(&statement).await.unwrap();
    let engine = FaultEngine::default();
    let search = Arc::new(Search::new(engine.clone(), db.clone()).with_sync_settings(settings()));
    let registry = Arc::new(SyncRegistry::new().register::<Item>());
    Fixture {
        db,
        engine,
        search,
        registry,
        dir,
    }
}

pub async fn drop_tables(db: &DatabaseConnection) {
    for table in [
        TABLE,
        POISON_TABLE,
        sync::OUTBOX_TABLE,
        sync::DEAD_LETTER_TABLE,
        sync::PROGRESS_TABLE,
    ] {
        let statement = Table::drop().table(table).if_exists().to_owned();
        db.execute(&statement).await.unwrap();
    }
}
