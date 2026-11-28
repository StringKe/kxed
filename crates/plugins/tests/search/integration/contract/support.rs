use kxed_plugins::seaorm::audit::{self, within_actor, Actor, ActorIdKind};
use kxed_plugins::seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectOptions, ConnectionTrait, Database,
    DatabaseConnection, Select,
};
use kxed_plugins::seaorm::SqlDialect;
use kxed_plugins::search::{
    ConfiguredSearchEngine, DatabaseEngine, FieldType, IndexSchema, MemoryEngine, OperationOutcome,
    Scope, Search, Searchable,
};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

pub const TABLE: &str = "kxed_search_articles";

type DateTimeUtc = kxed_plugins::seaorm::audit::DateTimeUtc;

/// 文档里的时刻统一写成 RFC 3339，纳秒精度保留。
fn rfc3339(at: DateTimeUtc) -> String {
    at.to_offset(time::UtcOffset::UTC)
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap()
}

fn at(stamp: &str) -> DateTimeUtc {
    DateTimeUtc::parse(stamp, &time::format_description::well_known::Rfc3339).unwrap()
}

pub mod article {
    use kxed_plugins::seaorm::audit::DateTimeUtc;
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugins::seaorm::audit]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_search_articles")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub tenant_id: i64,
        pub title: String,
        pub body: String,
        pub status: String,
        pub views: i64,
        pub published_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

pub use article::Entity as Article;

impl Searchable for Article {
    const INDEX: &'static str = "articles";
    type Doc = Value;

    fn key(model: &article::Model) -> String {
        model.id.to_string()
    }

    fn document(model: &article::Model) -> Option<Value> {
        if model.deleted_at.is_some() {
            return None;
        }
        Some(json!({
            "id": model.id,
            "tenant_id": model.tenant_id,
            "title": model.title,
            "body": model.body,
            "status": model.status,
            "views": model.views,
            "published_at": rfc3339(model.published_at),
        }))
    }

    fn schema() -> IndexSchema {
        IndexSchema::audited::<Article>(Self::INDEX)
            .searchable(["title", "body"])
            .filterable(["tenant_id", "status", "views"])
            .sortable(["views", "published_at"])
            .aggregatable(["tenant_id", "status", "views", "published_at"])
            .types([
                ("tenant_id", FieldType::Int),
                ("title", FieldType::Text),
                ("body", FieldType::Text),
                ("status", FieldType::Text),
                ("views", FieldType::Int),
                ("published_at", FieldType::Timestamp),
            ])
    }

    fn visible() -> Select<Article> {
        audit::find_visible::<Article>()
    }
}

/// 租户 1 有 id 1、2、3、5，租户 2 只有 id 4；id 1 与 id 2 相隔 40 分钟跨过 UTC 午夜，2026-09-27 是周日，因此 id 1 落在前一周。
const ROWS: [(i64, i64, &str, &str, &str, i64, &str); 5] = [
    (
        1,
        1,
        "Rust search engine",
        "fast retrieval",
        "published",
        10,
        "2026-09-27T23:30:00Z",
    ),
    (
        2,
        1,
        "Rust analytics",
        "group buckets",
        "draft",
        20,
        "2026-09-28T00:10:00Z",
    ),
    (
        3,
        1,
        "Cooking pasta",
        "tomato sauce",
        "published",
        30,
        "2026-09-28T12:00:00Z",
    ),
    (
        4,
        2,
        "Rust tenants",
        "isolation",
        "published",
        40,
        "2026-09-28T13:00:00Z",
    ),
    (
        5,
        1,
        "全文搜索引擎",
        "中文内容",
        "published",
        50,
        "2026-09-29T08:00:00Z",
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Memory,
    Database(SqlDialect),
    /// 保存文档副本的外部引擎，只由外部引擎的测试二进制构造。
    #[allow(dead_code)]
    External,
}

pub struct Fixture {
    pub db: Arc<DatabaseConnection>,
    pub search: Search,
    pub kind: Kind,
    /// 外部引擎各自的原生 SQL 方言与物理表名，由其测试二进制给出按 status 计数的语句。
    pub external_status_sql: Option<String>,
}

impl Fixture {
    /// 内存与外部引擎保存文档副本，业务行变化后未重新同步的 key 会在回表时计为 stale；数据库引擎直接读业务表，不会产生 stale。
    pub fn keeps_copies(&self) -> bool {
        matches!(self.kind, Kind::Memory | Kind::External)
    }

    /// 按 tenant 计数各 status 的只读语句，唯一绑定参数是 tenant id。
    pub fn raw_status_sql(&self) -> String {
        self.external_status_sql.clone().unwrap_or_else(|| {
            format!(
                "SELECT status, COUNT(*) AS total FROM {TABLE} WHERE tenant_id = {} AND deleted_at IS NULL GROUP BY status ORDER BY status",
                self.placeholder(1)
            )
        })
    }

    /// 不带 `LIMIT` 的 900 行结果；MySQL 的递归深度默认上限是 1000。
    pub fn raw_series_sql(&self) -> &'static str {
        "WITH RECURSIVE series(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM series WHERE n < 900) SELECT n FROM series"
    }

    /// PostgreSQL `simple` 配置与未用 ngram parser 的 MySQL 索引不切分中文。
    pub fn splits_cjk(&self) -> bool {
        !matches!(
            self.kind,
            Kind::Database(SqlDialect::Postgres | SqlDialect::MySql)
        )
    }

    pub fn placeholder(&self, position: usize) -> String {
        match self.kind {
            Kind::Database(SqlDialect::Postgres) => format!("${position}"),
            _ => "?".to_owned(),
        }
    }
}

pub fn tenant(id: i64) -> Scope {
    Scope::tenant("tenant_id", id)
}

pub fn actor() -> Actor {
    Actor::new("admin", "1").unwrap()
}

pub async fn memory() -> Fixture {
    let db = sqlite().await;
    fill(
        db,
        ConfiguredSearchEngine::Memory(MemoryEngine::new()),
        Kind::Memory,
    )
    .await
}

pub async fn sqlite_engine() -> Fixture {
    let db = sqlite().await;
    let engine = DatabaseEngine::new(db.clone(), SqlDialect::Sqlite);
    fill(
        db,
        ConfiguredSearchEngine::Database(engine),
        Kind::Database(SqlDialect::Sqlite),
    )
    .await
}

/// 指向隔离测试库的 PostgreSQL、MySQL 或 TiDB；每个场景前重建表。
pub async fn shared() -> Fixture {
    let url =
        std::env::var("KXED_TEST_SEARCH_DATABASE_URL").expect("set KXED_TEST_SEARCH_DATABASE_URL");
    let mut options = ConnectOptions::new(url);
    kxed_plugins::seaorm::bound_release(&mut options, Duration::from_secs(5), None);
    let db = Arc::new(Database::connect(options).await.unwrap());
    let engine = DatabaseEngine::detect(db.clone()).await.unwrap();
    let dialect = engine.dialect();
    fill(
        db,
        ConfiguredSearchEngine::Database(engine),
        Kind::Database(dialect),
    )
    .await
}

pub async fn sqlite() -> Arc<DatabaseConnection> {
    Arc::new(Database::connect("sqlite::memory:").await.unwrap())
}

pub async fn fill(
    db: Arc<DatabaseConnection>,
    backend: ConfiguredSearchEngine,
    kind: Kind,
) -> Fixture {
    let dialect = kxed_plugins::seaorm::dialect(&*db).await.unwrap();
    create_table(&db, dialect).await;
    let search = Search::new(backend, db.clone());
    search.prepare::<Article>().await.unwrap();
    for (id, tenant_id, title, body, status, views, published_at) in ROWS {
        let row = article::ActiveModel {
            id: Set(id),
            tenant_id: Set(tenant_id),
            title: Set(title.to_owned()),
            body: Set(body.to_owned()),
            status: Set(status.to_owned()),
            views: Set(views),
            published_at: Set(at(published_at)),
            ..Default::default()
        };
        let model = within_actor(actor(), row.insert(&*db)).await.unwrap();
        let outcome = search.sync::<Article>(&model, 1).await.unwrap();
        assert_eq!(outcome, OperationOutcome::Applied);
    }
    Fixture {
        db,
        search,
        kind,
        external_status_sql: None,
    }
}

async fn create_table(db: &DatabaseConnection, dialect: SqlDialect) {
    drop_table(db).await;
    let mut statement = Table::create();
    statement
        .table(TABLE)
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("tenant_id").big_integer().not_null())
        .col(ColumnDef::new("title").string_len(128).not_null())
        .col(ColumnDef::new("body").string_len(512).not_null())
        .col(ColumnDef::new("status").string_len(32).not_null())
        .col(ColumnDef::new("views").big_integer().not_null())
        .col(
            ColumnDef::new("published_at")
                .timestamp_with_time_zone()
                .not_null(),
        );
    for column in audit::columns(dialect, ActorIdKind::BigInt) {
        statement.col(column);
    }
    db.execute(&statement).await.unwrap();
    if dialect == SqlDialect::MySql {
        let index = format!("ALTER TABLE {TABLE} ADD FULLTEXT INDEX {TABLE}_text (title, body)");
        db.execute_unprepared(&index).await.unwrap();
    }
}

pub async fn drop_table(db: &DatabaseConnection) {
    let statement = Table::drop().table(TABLE).if_exists().to_owned();
    db.execute(&statement).await.unwrap();
}
