//! 每个可写外部引擎在真实服务器上跑完整同步链路：outbox 投递、并发写入下的零停机重建、再次重建。
//! 业务库是临时 SQLite；引擎地址沿用各引擎测试的环境变量，每个用例使用随机前缀并在结束时删除自己的索引。

use kxed_plugins::analytics::{ClickHouseEngine, ClickHouseOptions};
use kxed_plugins::seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectOptions, ConnectionTrait, Database,
    DatabaseConnection, EntityTrait, Select, TransactionTrait,
};
use kxed_plugins::search::sync::{self, ReindexOptions, SyncRegistry, SyncRelay, SyncSettings};
use kxed_plugins::search::{
    ConfiguredSearchEngine, ElasticsearchEngine, ElasticsearchOptions, FieldType, IndexSchema,
    IndexWriter, MeilisearchEngine, OpenSearchEngine, Refresh, Scope, Search, SearchRequest,
    Searchable, TypesenseEngine,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod item {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "reindex_items")]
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

use item::Entity as Item;

impl Searchable for Item {
    const INDEX: &'static str = "reindex_items";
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
            .types([("id", FieldType::Int), ("title", FieldType::Text)])
    }

    fn visible() -> Select<Item> {
        Item::find()
    }
}

fn prefix() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(
        "kxedr{}_{}_{next}_",
        std::process::id(),
        nanos.as_nanos() % 1_000_000_000_000
    )
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

fn key(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

struct Fixture {
    db: Arc<DatabaseConnection>,
    search: Arc<Search>,
    relay: SyncRelay,
    _dir: tempfile::TempDir,
}

async fn fixture(backend: ConfiguredSearchEngine) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("reindex.db").display()
    );
    let mut options = ConnectOptions::new(url);
    options.max_connections(4).sqlx_logging(false);
    let db = Arc::new(Database::connect(options).await.unwrap());
    db.execute_unprepared("PRAGMA journal_mode=WAL")
        .await
        .unwrap();
    sync::migrate(&db).await.unwrap();
    let table = Table::create()
        .table("reindex_items")
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(128).not_null())
        .col(ColumnDef::new("hidden").boolean().not_null())
        .to_owned();
    db.execute(&table).await.unwrap();
    let settings = SyncSettings {
        batch_size: 50,
        lease: Duration::from_secs(5),
        poll_interval: Duration::from_millis(10),
        max_backoff: Duration::from_millis(100),
        max_attempts: 3,
        import_page_size: 3,
    };
    let search = Arc::new(Search::new(backend, db.clone()).with_sync_settings(settings));
    search.prepare::<Item>().await.unwrap();
    let relay = SyncRelay::new(
        search.clone(),
        Arc::new(SyncRegistry::new().register::<Item>()),
    );
    Fixture {
        db,
        search,
        relay,
        _dir: dir,
    }
}

impl Fixture {
    async fn write(&self, id: i64, title: &str, hidden: bool, insert: bool) {
        let transaction = self.db.begin().await.unwrap();
        let row = item::ActiveModel {
            id: Set(id),
            title: Set(title.to_owned()),
            hidden: Set(hidden),
        };
        if insert {
            row.insert(&transaction).await.unwrap();
        } else {
            row.update(&transaction).await.unwrap();
        }
        self.search
            .record_change(&transaction, Item::INDEX, &id.to_string())
            .await
            .unwrap();
        transaction.commit().await.unwrap();
    }

    /// Typesense 不能按保留字段 `id` 排序，结果在本地按数值排序后比较。
    async fn search_keys(&self, text: &str) -> Vec<String> {
        self.search.engine().flush(Item::INDEX).await.unwrap();
        let request = SearchRequest::new(Scope::global()).text(text).page(0, 100);
        let mut keys = self.search.keys::<Item>(request).await.unwrap().keys;
        keys.sort_by_key(|key| key.parse::<i64>().unwrap());
        keys
    }

    async fn db_keys(&self) -> Vec<String> {
        let mut rows = Item::find().all(&*self.db).await.unwrap();
        rows.retain(|row| !row.hidden);
        rows.sort_by_key(|row| row.id);
        rows.iter().map(Item::key).collect()
    }
}

/// 重建期间持续写入与隐藏行，两次重建后别名下的内容与业务表逐行一致。
async fn reindex_scenario(backend: ConfiguredSearchEngine) {
    Box::pin(reindex_scenario_inner(backend)).await
}

async fn reindex_scenario_inner(backend: ConfiguredSearchEngine) {
    let fixture = Box::pin(fixture(backend)).await;
    for id in 1..=6 {
        fixture.write(id, "original", false, true).await;
    }
    fixture
        .relay
        .drain_for(Duration::from_secs(20))
        .await
        .unwrap();
    assert_eq!(fixture.search_keys("").await, fixture.db_keys().await);
    fixture.write(2, "renamed", false, false).await;

    let writer = async {
        for id in 10..=14 {
            fixture.write(id, "concurrent", false, true).await;
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        fixture.write(3, "gone", true, false).await;
    };
    let options = ReindexOptions {
        page_size: Some(2),
        ..ReindexOptions::default()
    };
    let (first, ()) = tokio::join!(fixture.relay.reindex::<Item>(options.clone()), writer);
    let first = first.unwrap();
    assert!(first.caught_up, "{first:?}");
    fixture
        .relay
        .drain_for(Duration::from_secs(20))
        .await
        .unwrap();
    assert_eq!(fixture.search_keys("").await, fixture.db_keys().await);
    assert_eq!(fixture.search_keys("renamed").await, ["2"]);

    fixture.write(4, "after first", false, false).await;
    let second = fixture.relay.reindex::<Item>(options).await.unwrap();
    assert_ne!(second.physical, first.physical);
    fixture
        .relay
        .drain_for(Duration::from_secs(20))
        .await
        .unwrap();
    assert_eq!(fixture.search_keys("").await, fixture.db_keys().await);
    assert_eq!(fixture.search_keys("after").await, ["4"]);
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 0));

    let engine = fixture.search.engine();
    for name in [
        second.physical.as_str(),
        first.physical.as_str(),
        Item::INDEX,
    ] {
        let _ = engine.drop_index(name).await;
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_ELASTICSEARCH_URL"]
async fn elasticsearch_reindexes_through_the_shared_scenario() {
    let options = ElasticsearchOptions::new()
        .with_index_prefix(prefix())
        .with_refresh(Refresh::WaitFor);
    let engine =
        ElasticsearchEngine::new(&env("KXED_TEST_SEARCH_ELASTICSEARCH_URL"), options).unwrap();
    reindex_scenario(ConfiguredSearchEngine::Elasticsearch(engine)).await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_OPENSEARCH_URL"]
async fn opensearch_reindexes_through_the_shared_scenario() {
    let options = ElasticsearchOptions::new()
        .with_index_prefix(prefix())
        .with_refresh(Refresh::WaitFor);
    let engine = OpenSearchEngine::new(&env("KXED_TEST_SEARCH_OPENSEARCH_URL"), options).unwrap();
    reindex_scenario(ConfiguredSearchEngine::OpenSearch(engine)).await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_CLICKHOUSE_URL"]
async fn clickhouse_reindexes_through_the_shared_scenario() {
    let mut options = ClickHouseOptions::new(env("KXED_TEST_SEARCH_CLICKHOUSE_URL"));
    options.table_prefix = prefix();
    reindex_scenario(ConfiguredSearchEngine::ClickHouse(
        ClickHouseEngine::new(options).unwrap(),
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_MEILISEARCH_URL"]
async fn meilisearch_reindexes_through_the_shared_scenario() {
    let url = env("KXED_TEST_SEARCH_MEILISEARCH_URL");
    let engine = MeilisearchEngine::new(
        &url,
        &key("KXED_TEST_SEARCH_MEILISEARCH_KEY"),
        Duration::from_secs(10),
    )
    .unwrap()
    .with_index_prefix(prefix())
    .unwrap();
    reindex_scenario(ConfiguredSearchEngine::Meilisearch(engine)).await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_TYPESENSE_URL"]
async fn typesense_reindexes_through_the_shared_scenario() {
    let url = env("KXED_TEST_SEARCH_TYPESENSE_URL");
    let engine = TypesenseEngine::new(
        &url,
        &key("KXED_TEST_SEARCH_TYPESENSE_KEY"),
        Duration::from_secs(10),
    )
    .unwrap()
    .with_index_prefix(prefix())
    .unwrap();
    reindex_scenario(ConfiguredSearchEngine::Typesense(engine)).await;
}
