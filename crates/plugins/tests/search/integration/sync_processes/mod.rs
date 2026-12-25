//! 真实多进程的同步合同：relay 子进程共享业务库与 Elasticsearch，父进程持续提交变更，期间注入进程、网络或业务库故障。
//! 排空后索引必须与业务表逐行一致，且没有 dead letter。需要 `KXED_TEST_SEARCH_DATABASE_URL` 与 `KXED_TEST_SEARCH_ELASTICSEARCH_URL`。

mod kill_stop;
mod outage;
mod partition;
mod proxy;
mod relays;

pub use relays::{Relays, wall_seconds};

use kxed_core::plugin::PluginStopSignal;
use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectOptions, ConnectionTrait, Database,
    DatabaseConnection, EntityTrait, Select, TransactionTrait,
};
use kxed_plugins::search::sync::{self, SyncRegistry, SyncRelay, SyncSettings};
use kxed_plugins::search::{
    ElasticsearchEngine, ElasticsearchOptions, FieldType, Filter, IndexSchema, IndexWriter, Scope,
    Search, SearchEngine, SearchRequest, Searchable, Total,
};
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const TABLE: &str = "kxed_search_proc_items";
const ROWS: i64 = 200;
const DATABASE: &str = "KXED_TEST_SEARCH_DATABASE_URL";
const ENGINE: &str = "KXED_TEST_SEARCH_ELASTICSEARCH_URL";
const CHILD_PREFIX: &str = "KXED_TEST_SEARCH_CHILD_SYNC_PREFIX";
const CHILD_SCHEMA: &str = "KXED_TEST_SEARCH_CHILD_SYNC_SCHEMA";
const CHILD_METRICS: &str = "KXED_TEST_SEARCH_CHILD_SYNC_METRICS";
const LEASE: Duration = Duration::from_secs(2);
/// relay 的引擎单次写入期限短于四分之三租约，与 plugin 加载配置时的校验一致。
const ENGINE_TIMEOUT: Duration = Duration::from_secs(1);
const METRICS_INTERVAL: Duration = Duration::from_millis(100);

mod item {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_search_proc_items")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub rev: i64,
        pub hidden: bool,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use item::Entity as Item;

impl Searchable for Item {
    const INDEX: &'static str = "proc_items";
    type Doc = Value;

    fn key(model: &item::Model) -> String {
        model.id.to_string()
    }

    fn document(model: &item::Model) -> Option<Value> {
        (!model.hidden).then(
            || json!({"id": model.id, "rev": model.rev, "title": format!("item {}", model.id)}),
        )
    }

    fn schema() -> IndexSchema {
        IndexSchema::of::<Item>(Self::INDEX)
            .searchable(["title"])
            .filterable(["id", "rev"])
            .types([
                ("id", FieldType::Int),
                ("rev", FieldType::Int),
                ("title", FieldType::Text),
            ])
    }

    fn visible() -> Select<Item> {
        Item::find()
    }
}

fn settings() -> SyncSettings {
    SyncSettings {
        batch_size: 25,
        lease: LEASE,
        poll_interval: Duration::from_millis(50),
        max_backoff: Duration::from_millis(500),
        max_attempts: 50,
        import_page_size: 100,
    }
}

/// 一个进程连接的业务库与引擎地址；outbox、进度表与业务表建在 `schema`（PostgreSQL）或同名库（MySQL、TiDB）里，同一测试进程里并发的场景各用自己的 schema 与索引前缀，互不删表。
#[derive(Clone)]
pub struct Endpoints {
    pub database: String,
    pub engine: String,
    pub schema: String,
    pub prefix: String,
}

impl Endpoints {
    pub fn from_env(schema: &str, prefix: &str) -> Self {
        Self {
            database: std::env::var(DATABASE).expect("set KXED_TEST_SEARCH_DATABASE_URL"),
            engine: std::env::var(ENGINE).expect("set KXED_TEST_SEARCH_ELASTICSEARCH_URL"),
            schema: schema.to_owned(),
            prefix: format!("{prefix}{}_", std::process::id()),
        }
    }
}

fn is_postgres(url: &str) -> bool {
    url.starts_with("postgres:") || url.starts_with("postgresql:")
}

fn isolated_options(ends: &Endpoints) -> ConnectOptions {
    let base = ends.database.as_str();
    if is_postgres(base) {
        let mut options = ConnectOptions::new(base.to_owned());
        options.set_schema_search_path(ends.schema.clone());
        return options;
    }
    let authority = base.find("://").map_or(0, |scheme| scheme + 3);
    let path = base[authority..]
        .find('/')
        .map_or(base.len(), |slash| authority + slash);
    let query = base[path..]
        .find('?')
        .map_or(base.len(), |mark| path + mark);
    ConnectOptions::new(format!(
        "{}/{}{}",
        &base[..path],
        ends.schema,
        &base[query..]
    ))
}

async fn connect(
    ends: &Endpoints,
    options: ElasticsearchOptions,
) -> (Arc<DatabaseConnection>, Arc<Search<ElasticsearchEngine>>) {
    let db = Arc::new(Database::connect(isolated_options(ends)).await.unwrap());
    let options = options.with_index_prefix(ends.prefix.clone());
    let engine = ElasticsearchEngine::new(&ends.engine, options).unwrap();
    let search = Search::new(engine, db.clone()).with_sync_settings(settings());
    (db, Arc::new(search))
}

/// 父进程以 `--exact sync_processes::relay_entry` 重新执行本测试二进制；单独运行时缺变量即失败，轮次用 `--skip` 排除它。
/// 子进程以托管循环运行 relay，并周期性把指标写到父进程给的文件：SIGKILL 与 SIGSTOP 下没有退出时机。
#[tokio::test]
#[ignore = "child process entry of the sync_processes scenarios"]
async fn relay_entry() {
    let child = |name: &str| std::env::var(name).expect("set by the sync_processes parent");
    let ends = Endpoints {
        database: child(DATABASE),
        engine: child(ENGINE),
        schema: child(CHILD_SCHEMA),
        prefix: child(CHILD_PREFIX),
    };
    let handle = PrometheusBuilder::new().install_recorder().unwrap();
    let options = ElasticsearchOptions::new().with_timeout(ENGINE_TIMEOUT);
    let (_db, search) = connect(&ends, options).await;
    let relay = Arc::new(SyncRelay::new(
        search,
        Arc::new(SyncRegistry::new().register::<Item>()),
    ));
    let (_signal, stop) = PluginStopSignal::new();
    tokio::select! {
        _ = relay.run(stop) => panic!("the relay loop returned without a stop signal"),
        () = publish_metrics(handle, PathBuf::from(child(CHILD_METRICS))) => {}
    }
}

async fn publish_metrics(handle: PrometheusHandle, path: PathBuf) {
    let staging = path.with_extension("tmp");
    loop {
        std::fs::write(&staging, handle.render()).unwrap();
        std::fs::rename(&staging, &path).unwrap();
        tokio::time::sleep(METRICS_INTERVAL).await;
    }
}

/// 测试账户需要建 schema 或库的权限。
async fn recreate_isolated(ends: &Endpoints, create: bool) {
    let admin = Database::connect(ends.database.as_str()).await.unwrap();
    let schema = &ends.schema;
    let statements: &[String] = &if is_postgres(&ends.database) {
        [
            format!("DROP SCHEMA IF EXISTS {schema} CASCADE"),
            format!("CREATE SCHEMA {schema}"),
        ]
    } else {
        [
            format!("DROP DATABASE IF EXISTS {schema}"),
            format!("CREATE DATABASE {schema}"),
        ]
    };
    let statements = if create { statements } else { &statements[..1] };
    for statement in statements {
        admin.execute_unprepared(statement).await.unwrap();
    }
    admin.close().await.unwrap();
}

/// 建 schema、同步表、业务表与索引，并以版本 1 写入全部行。
pub async fn setup(
    ends: &Endpoints,
) -> (Arc<DatabaseConnection>, Arc<Search<ElasticsearchEngine>>) {
    recreate_isolated(ends, true).await;
    let (db, search) = connect(ends, ElasticsearchOptions::new()).await;
    sync::migrate(&db).await.unwrap();
    let create = format!(
        "CREATE TABLE {TABLE} (id BIGINT PRIMARY KEY, rev BIGINT NOT NULL, hidden BOOLEAN NOT NULL)"
    );
    db.execute_unprepared(&create).await.unwrap();
    search.engine().ensure_index(&Item::schema()).await.unwrap();
    for id in 1..=ROWS {
        write(&db, &search, id, 1, true).await;
    }
    (db, search)
}

pub async fn teardown(ends: &Endpoints, search: &Search<ElasticsearchEngine>) {
    search.engine().drop_index(Item::INDEX).await.unwrap();
    recreate_isolated(ends, false).await;
}

pub async fn write(
    db: &DatabaseConnection,
    search: &Search<ElasticsearchEngine>,
    id: i64,
    rev: i64,
    insert: bool,
) {
    let transaction = db.begin().await.unwrap();
    let row = item::ActiveModel {
        id: Set(id),
        rev: Set(rev),
        hidden: Set(rev % 7 == 3),
    };
    if insert {
        row.insert(&transaction).await.unwrap();
    } else {
        row.update(&transaction).await.unwrap();
    }
    search
        .record_change(&transaction, Item::INDEX, &id.to_string())
        .await
        .unwrap();
    transaction.commit().await.unwrap();
}

/// 按伪随机顺序更新行，每次把该行版本加一；同一序列可在多个阶段之间接续。
pub struct Churn {
    revs: Vec<i64>,
    seed: u64,
}

impl Churn {
    pub fn new() -> Self {
        Self {
            revs: vec![1; ROWS as usize + 1],
            seed: 0x9e37_79b9,
        }
    }

    pub fn next(&mut self) -> (i64, i64) {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        let id = (self.seed % ROWS as u64) as i64 + 1;
        self.revs[id as usize] += 1;
        (id, self.revs[id as usize])
    }

    pub async fn run_for(
        &mut self,
        db: &DatabaseConnection,
        search: &Search<ElasticsearchEngine>,
        span: Duration,
    ) {
        let started = Instant::now();
        while started.elapsed() < span {
            let (id, rev) = self.next();
            write(db, search, id, rev, false).await;
        }
    }
}

/// 积压在 `EVENT_LIMIT` 内排空，且任何时刻都没有 dead letter。
pub async fn drained(search: &Search<ElasticsearchEngine>, what: &str) {
    crate::support::until_async(what, async || {
        let status = search.sync_status(Item::INDEX).await.unwrap();
        assert_eq!(status.dead_letters, 0, "{what}: {status:?}");
        if status.pending > 0 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        status.pending == 0
    })
    .await;
}

/// 每个可见行都能按 (id, rev) 精确命中，文档总数等于可见行数：没有丢失、没有过期修订覆盖、没有残留删除。
pub async fn assert_index_matches(db: &DatabaseConnection, search: &Search<ElasticsearchEngine>) {
    search.engine().flush(Item::INDEX).await.unwrap();
    let rows = Item::find().all(db).await.unwrap();
    let visible: Vec<_> = rows.iter().filter(|row| !row.hidden).collect();
    let all = SearchRequest::new(Scope::global()).page(0, 1_000);
    let hits = search.engine().search(&Item::schema(), &all).await.unwrap();
    assert_eq!(hits.total, Total::Exact(visible.len() as u64));
    for row in visible {
        let request = SearchRequest::new(Scope::global())
            .filter(Filter::eq("id", row.id))
            .filter(Filter::eq("rev", row.rev));
        let hits = search
            .engine()
            .search(&Item::schema(), &request)
            .await
            .unwrap();
        assert_eq!(
            hits.keys,
            [row.id.to_string()],
            "row {} rev {}",
            row.id,
            row.rev
        );
    }
}
