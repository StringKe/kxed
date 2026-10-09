//! 真实多进程的同步合同：三个 relay 子进程共享业务库与 Elasticsearch，父进程持续提交变更，
//! 期间 SIGKILL 一个子进程、SIGSTOP 另一个超过租约再恢复。排空后索引必须与业务表逐行一致，
//! 且没有 dead letter。需要 `KXED_TEST_SEARCH_DATABASE_URL` 与 `KXED_TEST_SEARCH_ELASTICSEARCH_URL`。

use kxed_plugin_seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectOptions, ConnectionTrait, Database,
    DatabaseConnection, EntityTrait, Select, TransactionTrait,
};
use kxed_plugin_search::sync::{self, SyncRegistry, SyncRelay, SyncSettings};
use kxed_plugin_search::{
    ElasticsearchEngine, ElasticsearchOptions, FieldType, Filter, IndexSchema, IndexWriter, Scope,
    Search, SearchEngine, SearchRequest, Searchable, Total,
};
use serde_json::{json, Value};
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, Instant};

const TABLE: &str = "kxed_search_proc_items";
const ISOLATED: &str = "kxed_search_proc";
const ROWS: i64 = 200;
const CHILD: &str = "KXED_SEARCH_SYNC_CHILD_PREFIX";
const LEASE: Duration = Duration::from_secs(2);

mod item {
    use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};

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

fn base_url() -> String {
    std::env::var("KXED_TEST_SEARCH_DATABASE_URL").expect("set KXED_TEST_SEARCH_DATABASE_URL")
}

fn is_postgres(url: &str) -> bool {
    url.starts_with("postgres:") || url.starts_with("postgresql:")
}

/// 与同库运行的 `shared_database_sync` 分开：outbox、dead letter 与进度表建在独立 schema（PostgreSQL）或库（MySQL、TiDB）里。
fn isolated_options(base: &str) -> ConnectOptions {
    if is_postgres(base) {
        let mut options = ConnectOptions::new(base.to_owned());
        options.set_schema_search_path(ISOLATED);
        return options;
    }
    let authority = base.find("://").map_or(0, |scheme| scheme + 3);
    let path = base[authority..]
        .find('/')
        .map_or(base.len(), |slash| authority + slash);
    let query = base[path..]
        .find('?')
        .map_or(base.len(), |mark| path + mark);
    ConnectOptions::new(format!("{}/{ISOLATED}{}", &base[..path], &base[query..]))
}

async fn connect(prefix: &str) -> (Arc<DatabaseConnection>, Arc<Search<ElasticsearchEngine>>) {
    let cluster = std::env::var("KXED_TEST_SEARCH_ELASTICSEARCH_URL")
        .expect("set KXED_TEST_SEARCH_ELASTICSEARCH_URL");
    let db = Arc::new(
        Database::connect(isolated_options(&base_url()))
            .await
            .unwrap(),
    );
    let engine =
        ElasticsearchEngine::new(&cluster, ElasticsearchOptions::new().index_prefix(prefix))
            .unwrap();
    let search = Search::new(engine, db.clone()).with_sync_settings(settings());
    (db, Arc::new(search))
}

/// 父进程以 `--exact sync_processes::child_relay` 重新执行本测试二进制；单独运行时缺变量即失败，轮次用 `--skip` 排除它。
#[tokio::test]
#[ignore = "child process entry of relays_survive_kill_and_stop"]
async fn child_relay() {
    let prefix = std::env::var(CHILD)
        .expect("KXED_SEARCH_SYNC_CHILD_PREFIX is set by relays_survive_kill_and_stop");
    let (_db, search) = connect(&prefix).await;
    let relay = SyncRelay::new(search, Arc::new(SyncRegistry::new().register::<Item>()));
    loop {
        match relay.run_once().await {
            Ok(report) if report.claimed > 0 => {}
            Ok(_) => tokio::time::sleep(settings().poll_interval).await,
            Err(error) => {
                eprintln!("child relay error: {error}");
                tokio::time::sleep(settings().poll_interval).await;
            }
        }
    }
}

fn spawn(prefix: &str) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "sync_processes::child_relay",
            "--ignored",
            "--nocapture",
        ])
        .env(CHILD, prefix)
        .spawn()
        .unwrap()
}

fn signal(child: &Child, name: &str) {
    let status = Command::new("kill")
        .args([name, &child.id().to_string()])
        .status()
        .unwrap();
    assert!(status.success(), "kill {name}");
}

/// 测试账户需要建 schema 或库的权限。
async fn recreate_isolated(create: bool) {
    let base = base_url();
    let admin = Database::connect(base.as_str()).await.unwrap();
    let statements: &[String] = &if is_postgres(&base) {
        [
            format!("DROP SCHEMA IF EXISTS {ISOLATED} CASCADE"),
            format!("CREATE SCHEMA {ISOLATED}"),
        ]
    } else {
        [
            format!("DROP DATABASE IF EXISTS {ISOLATED}"),
            format!("CREATE DATABASE {ISOLATED}"),
        ]
    };
    let statements = if create { statements } else { &statements[..1] };
    for statement in statements {
        admin.execute_unprepared(statement).await.unwrap();
    }
    admin.close().await.unwrap();
}

async fn reset(db: &DatabaseConnection) {
    sync::migrate(db).await.unwrap();
    let create = format!("CREATE TABLE {TABLE} (id BIGINT PRIMARY KEY, rev BIGINT NOT NULL, hidden BOOLEAN NOT NULL)");
    db.execute_unprepared(&create).await.unwrap();
}

async fn write(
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

/// 每个可见行都能按 (id, rev) 精确命中，文档总数等于可见行数：没有丢失、没有旧版本覆盖、没有残留删除。
async fn assert_index_matches(db: &DatabaseConnection, search: &Search<ElasticsearchEngine>) {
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

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_DATABASE_URL and KXED_TEST_SEARCH_ELASTICSEARCH_URL"]
async fn relays_survive_kill_and_stop() {
    let prefix = format!("kxedp{}_", std::process::id());
    recreate_isolated(true).await;
    let (db, search) = connect(&prefix).await;
    reset(&db).await;
    search.engine().ensure_index(&Item::schema()).await.unwrap();
    for id in 1..=ROWS {
        write(&db, &search, id, 1, true).await;
    }
    let mut children: Vec<Child> = (0..3).map(|_| spawn(&prefix)).collect();
    let mut revs = vec![1_i64; ROWS as usize + 1];
    let mut seed = 0x9e37_79b9_u64;
    let started = Instant::now();
    let (mut killed, mut stopped, mut resumed) = (false, false, false);
    while started.elapsed() < Duration::from_secs(12) {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let id = (seed % ROWS as u64) as i64 + 1;
        revs[id as usize] += 1;
        write(&db, &search, id, revs[id as usize], false).await;
        let elapsed = started.elapsed();
        if !killed && elapsed > Duration::from_secs(2) {
            children[0].kill().unwrap();
            children[0].wait().unwrap();
            killed = true;
        }
        if !stopped && elapsed > Duration::from_secs(3) {
            signal(&children[1], "-STOP");
            stopped = true;
        }
        if !resumed && elapsed > Duration::from_secs(3) + LEASE * 3 {
            signal(&children[1], "-CONT");
            resumed = true;
        }
    }
    let deadline = Instant::now() + crate::support::EVENT_LIMIT;
    loop {
        let status = search.sync_status(Item::INDEX).await.unwrap();
        if status.pending == 0 {
            assert_eq!(status.dead_letters, 0);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "backlog did not drain: {status:?}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_index_matches(&db, &search).await;
    for child in &mut children[1..] {
        child.kill().unwrap();
        child.wait().unwrap();
    }
    search.engine().drop_index(Item::INDEX).await.unwrap();
    recreate_isolated(false).await;
}
