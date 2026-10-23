use crate::sync::engine::FaultEngine;
use kxed_plugin_seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugin_seaorm::sea_orm::sqlx::{
    self, sqlite::SqliteConnectOptions, Connection, SqliteConnection,
};
use kxed_plugin_seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectOptions, ConnectionTrait, Database,
    DatabaseConnection, EntityTrait, Select, Statement, TransactionTrait,
};
use kxed_plugin_seaorm::SqlDialect;
use kxed_plugin_search::sync::{self, SyncRegistry, SyncRelay, SyncSettings};
use kxed_plugin_search::{IndexSchema, Search, Searchable};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;

pub const TABLE: &str = "kxed_search_sync_items";
pub const POISON_TABLE: &str = "kxed_search_sync_poison";

pub mod item {
    use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};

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

    /// `hidden` 的行不应出现在索引里，同步为删除。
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

/// 场景间只共享数据库；每个 relay 有自己的租约令牌，引擎状态经 `FaultEngine` 克隆共享。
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

    /// 同一数据库与引擎上换一组运行参数，模拟另一个进程。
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

    /// 同一个 SQLite 文件上的另一组连接：锁被占用时最多等 `busy_timeout`，之后得到 `SQLITE_BUSY`。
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

    /// 独立连接上的 `BEGIN EXCLUSIVE`：回滚日志模式下其他连接的读写都会遇到锁，直到这条连接 ROLLBACK。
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

    /// outbox 全部行的 attempts，按序号排列。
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

    /// outbox 每行是否仍由 `owner` 的某个令牌（`{owner}:{序号}`）持有，按序号排列；交还后为 false。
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

/// 回滚日志模式：持锁连接的 `BEGIN EXCLUSIVE` 同时挡住其他连接的读，WAL 下读不受写锁影响。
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

/// 指向隔离测试库的 PostgreSQL、MySQL 或 TiDB；每个场景前重建全部同步表与业务表。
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

const SQLITE_TRIGGER: &str = "CREATE TRIGGER {trigger} AFTER INSERT ON {outbox} WHEN NEW.item_key = '{on}' BEGIN {action}; END";
const POSTGRES_FUNCTION: &str = "CREATE OR REPLACE FUNCTION {trigger}() RETURNS trigger AS $$ BEGIN IF NEW.item_key = '{on}' THEN {action}; END IF; RETURN NEW; END $$ LANGUAGE plpgsql";
const POSTGRES_TRIGGER: &str =
    "CREATE TRIGGER {trigger} AFTER INSERT ON {outbox} FOR EACH ROW EXECUTE FUNCTION {trigger}()";
const MYSQL_TRIGGER: &str = "CREATE TRIGGER {trigger} AFTER INSERT ON {outbox} FOR EACH ROW BEGIN IF NEW.item_key = '{on}' THEN {action}; END IF; END";
const PLANT: &str = "INSERT INTO {dead} (index_name, item_key, seq, reason, attempts, failed_at) VALUES (NEW.index_name, '{planted}', 0, 'planted during a replay', 1, 0)";

/// outbox 插入触发器的动作：插入 key `on` 时让语句失败，或在同一事务里往 dead letter 表追加一条 key 为 `planted` 的死信。
pub enum OutboxFault<'a> {
    Reject { on: &'a str },
    Plant { on: &'a str, planted: &'a str },
}

/// 在库里制造重放途中的存储错误与并发写入。TiDB 不支持触发器，用到它的场景只在 SQLite、PostgreSQL 与 MySQL 上运行。
pub async fn install_outbox_trigger(db: &DatabaseConnection, fault: OutboxFault<'_>) {
    let dialect = kxed_plugin_seaorm::dialect(db).await.unwrap();
    let (on, action) = match fault {
        OutboxFault::Reject { on } => (on, reject(dialect).to_owned()),
        OutboxFault::Plant { on, planted } => (on, PLANT.replace("{planted}", planted)),
    };
    let templates: &[&str] = match dialect {
        SqlDialect::Sqlite => &[SQLITE_TRIGGER],
        SqlDialect::Postgres => &[POSTGRES_FUNCTION, POSTGRES_TRIGGER],
        SqlDialect::MySql => &[MYSQL_TRIGGER],
        other => panic!(
            "{other:?} has no triggers; run shared_database_sync_triggers on PostgreSQL or MySQL"
        ),
    };
    for template in templates {
        let statement = template.replace("{on}", on).replace("{action}", &action);
        db.execute_unprepared(&tables(&statement)).await.unwrap();
    }
}

pub async fn drop_outbox_trigger(db: &DatabaseConnection) {
    let statements: &[&str] = match kxed_plugin_seaorm::dialect(db).await.unwrap() {
        SqlDialect::Postgres => &[
            "DROP TRIGGER IF EXISTS {trigger} ON {outbox}",
            "DROP FUNCTION IF EXISTS {trigger}()",
        ],
        _ => &["DROP TRIGGER IF EXISTS {trigger}"],
    };
    for statement in statements {
        db.execute_unprepared(&tables(statement)).await.unwrap();
    }
}

fn reject(dialect: SqlDialect) -> &'static str {
    match dialect {
        SqlDialect::Sqlite => "SELECT RAISE(ABORT, 'scripted outbox fault')",
        SqlDialect::Postgres => "RAISE EXCEPTION 'scripted outbox fault'",
        _ => "SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'scripted outbox fault'",
    }
}

fn tables(template: &str) -> String {
    template
        .replace("{trigger}", "kxed_test_outbox_fault")
        .replace("{outbox}", sync::OUTBOX_TABLE)
        .replace("{dead}", sync::DEAD_LETTER_TABLE)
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
