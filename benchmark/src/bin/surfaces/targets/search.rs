use super::support::{IO_LIMIT, text};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use kxed::plugins::analytics::{
    AnalyticsEngine, AnalyticsQuery, ClickHouseEngine, ClickHouseOptions, Dimension, Metric,
};
use kxed::plugins::seaorm::SqlDialect;
use kxed::plugins::search::{
    ConfiguredSearchEngine, DatabaseEngine, Engine, FieldType, IndexOperation, IndexSchema,
    IndexWriter, MeilisearchEngine, OperationOutcome, Scope, SearchEngine, SearchError,
    SearchRequest, SortOrder, TypesenseEngine,
};
use kxed::serde_json::{Value, json};
use sea_orm::{ConnectOptions, ConnectionTrait, Database};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use uuid::Uuid;

const PG_URL: &str = "KXED_BENCH_SURFACES_SEARCH_PG_URL";
const MEILI_URL: &str = "KXED_BENCH_SURFACES_SEARCH_MEILISEARCH_URL";
const MEILI_KEY: &str = "KXED_BENCH_SURFACES_SEARCH_MEILISEARCH_KEY";
const TYPESENSE_URL: &str = "KXED_BENCH_SURFACES_SEARCH_TYPESENSE_URL";
const TYPESENSE_KEY: &str = "KXED_BENCH_SURFACES_SEARCH_TYPESENSE_KEY";
const CLICKHOUSE_URL: &str = "KXED_BENCH_SURFACES_SEARCH_CLICKHOUSE_URL";

const INDEX: &str = "s23";
const ROWS: u64 = 5_000;
const LOAD_BATCH: usize = 1_000;
/// 与 S12 的存储连接数一致；N=10 时合计 40 条，留在 PostgreSQL 默认 100 条连接之内。
const POOL_SIZE: u32 = 4;
const PAGE_LIMIT: u32 = 20;
const GROUP_LIMIT: usize = 10;
const ANALYZE_EVERY: u64 = 8;
const ENGINE_TIMEOUT: Duration = Duration::from_secs(10);
const WORDS: [&str; 16] = [
    "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet",
    "kilo", "lima", "mike", "november", "oscar", "papa",
];

type Backend = (Arc<ConfiguredSearchEngine>, IndexSchema, StopFuture);

/// 一次操作是租户 1 内的单词检索（第一页 20 条）；每第 8 次改为按 category 的分组计数取前 10。
/// kxed 模式经 DatabaseEngine 查 PostgreSQL 业务表，其余模式经对应外部引擎；每个进程独立表名或索引前缀。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let tag = format!(
        "{}_{}",
        std::process::id(),
        &Uuid::new_v4().simple().to_string()[..8]
    );
    let (backend, schema, stop) = match mode.as_str() {
        "kxed" => postgres(&tag).await?,
        "meilisearch" | "typesense" | "clickhouse" => external(&mode, &tag).await?,
        other => return Err(format!("S23 has no mode {other}")),
    };
    let counter = Arc::new(AtomicU64::new(0));
    Ok(Target::new(
        move || {
            let (backend, schema) = (backend.clone(), schema.clone());
            let offset = counter.fetch_add(1, Ordering::Relaxed);
            Box::pin(async move {
                Ok(Box::new(Retrieve {
                    backend,
                    schema,
                    offset,
                    sequence: 0,
                }) as Box<dyn Client>)
            })
        },
        stop,
    ))
}

fn var(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} is not set"))
}

fn schema(table: &str) -> IndexSchema {
    IndexSchema::new(INDEX, table, "id")
        .searchable(["title"])
        .filterable(["tenant_id", "category"])
        .sortable(["views"])
        .aggregatable(["tenant_id", "category", "views"])
        .types([
            ("tenant_id", FieldType::Int),
            ("category", FieldType::Int),
            ("title", FieldType::Text),
            ("views", FieldType::Int),
        ])
}

fn tenant_id(id: u64) -> u64 {
    id % 4
}

fn category(id: u64) -> u64 {
    id % 50
}

fn views(id: u64) -> u64 {
    id * 37 % 10_000
}

/// 第二个词与租户互不相关，租户 1 内每个词都有数百条匹配，分页恒满 20 条。
fn title(id: u64) -> String {
    let first = WORDS[(id % 16) as usize];
    let second = WORDS[(id / 16 % 16) as usize];
    format!("{first} {second} doc{id}")
}

fn document(id: u64) -> Value {
    json!({"id": id, "tenant_id": tenant_id(id), "category": category(id), "title": title(id), "views": views(id)})
}

async fn postgres(tag: &str) -> Result<Backend, String> {
    let table = format!("kxed_s23_{tag}");
    let mut options = ConnectOptions::new(var(PG_URL)?);
    options
        .max_connections(POOL_SIZE)
        .min_connections(POOL_SIZE)
        .sqlx_logging(false);
    let db = Arc::new(Database::connect(options).await.map_err(text)?);
    let drop_sql = format!("DROP TABLE IF EXISTS {table}");
    db.execute_unprepared(&drop_sql).await.map_err(text)?;
    let create = format!(
        "CREATE TABLE {table} (id BIGINT PRIMARY KEY, tenant_id BIGINT NOT NULL, category BIGINT NOT NULL, title VARCHAR(128) NOT NULL, views BIGINT NOT NULL)"
    );
    db.execute_unprepared(&create).await.map_err(text)?;
    for start in (0..ROWS).step_by(LOAD_BATCH) {
        let end = (start + LOAD_BATCH as u64).min(ROWS);
        let values: Vec<String> = (start..end)
            .map(|id| {
                let (tenant, category, views) = (tenant_id(id), category(id), views(id));
                format!("({id}, {tenant}, {category}, '{}', {views})", title(id))
            })
            .collect();
        let insert = format!(
            "INSERT INTO {table} (id, tenant_id, category, title, views) VALUES {}",
            values.join(", ")
        );
        db.execute_unprepared(&insert).await.map_err(text)?;
    }
    db.execute_unprepared(&format!("ANALYZE {table}"))
        .await
        .map_err(text)?;
    let backend =
        ConfiguredSearchEngine::Database(DatabaseEngine::new(db.clone(), SqlDialect::Postgres));
    let schema = schema(&table);
    let stop: StopFuture = Box::pin(async move {
        db.execute_unprepared(&drop_sql).await.map_err(text)?;
        db.close_by_ref().await.map_err(text)
    });
    Ok((Arc::new(backend), schema, stop))
}

async fn external(mode: &str, tag: &str) -> Result<Backend, String> {
    let prefix = format!("kxed_s23_{tag}_");
    let backend = match mode {
        "meilisearch" => {
            let engine = MeilisearchEngine::new(&var(MEILI_URL)?, &var(MEILI_KEY)?, ENGINE_TIMEOUT)
                .and_then(|engine| engine.with_index_prefix(prefix));
            ConfiguredSearchEngine::Meilisearch(engine.map_err(text)?)
        }
        "typesense" => {
            let engine =
                TypesenseEngine::new(&var(TYPESENSE_URL)?, &var(TYPESENSE_KEY)?, ENGINE_TIMEOUT)
                    .and_then(|engine| engine.with_index_prefix(prefix));
            ConfiguredSearchEngine::Typesense(engine.map_err(text)?)
        }
        _ => {
            let mut options = ClickHouseOptions::new(var(CLICKHOUSE_URL)?);
            options.table_prefix = prefix;
            options.timeout = ENGINE_TIMEOUT;
            ConfiguredSearchEngine::ClickHouse(ClickHouseEngine::new(options).map_err(text)?)
        }
    };
    let schema = schema(INDEX);
    backend.ensure_index(&schema).await.map_err(text)?;
    let batch = (backend.capabilities().max_batch_docs as usize).min(LOAD_BATCH);
    let ids: Vec<u64> = (0..ROWS).collect();
    for chunk in ids.chunks(batch) {
        let ops = chunk
            .iter()
            .map(|&id| IndexOperation::Upsert {
                key: id.to_string(),
                version: 1,
                document: document(id),
            })
            .collect();
        for outcome in backend.upsert_batch(INDEX, ops).await.map_err(text)? {
            if !matches!(
                outcome,
                OperationOutcome::Applied | OperationOutcome::Ignored
            ) {
                return Err(format!("S23 load failed: {outcome:?}"));
            }
        }
    }
    backend.flush(INDEX).await.map_err(text)?;
    let backend = Arc::new(backend);
    let cleanup = backend.clone();
    let stop: StopFuture = Box::pin(async move { cleanup.drop_index(INDEX).await.map_err(text) });
    Ok((backend, schema, stop))
}

struct Retrieve {
    backend: Arc<ConfiguredSearchEngine>,
    schema: IndexSchema,
    offset: u64,
    sequence: u64,
}

impl Retrieve {
    async fn keys(&self) -> Result<Outcome, String> {
        let word = WORDS[((self.offset + self.sequence) % 16) as usize];
        let request = SearchRequest::new(Scope::tenant("tenant_id", 1))
            .text(word)
            .page(0, PAGE_LIMIT);
        let result = tokio::time::timeout(IO_LIMIT, self.backend.search(&self.schema, &request))
            .await
            .map_err(|_| format!("search {word} timed out"))?;
        match result {
            Ok(hits) if hits.keys.len() == PAGE_LIMIT as usize => Ok(Outcome::Accepted),
            Ok(hits) => Err(format!("search {word} returned {} keys", hits.keys.len())),
            Err(SearchError::Unavailable) => Ok(Outcome::Rejected),
            Err(error) => Err(format!("search {word}: {error}")),
        }
    }

    async fn analyze(&self) -> Result<Outcome, String> {
        let query = AnalyticsQuery::new(self.schema.clone(), Scope::tenant("tenant_id", 1))
            .group_by(Dimension::field("category"))
            .metric(Metric::Count)
            .order_by("count", SortOrder::Desc)
            .limit(GROUP_LIMIT as u32);
        let result = tokio::time::timeout(IO_LIMIT, self.backend.analyze(&query))
            .await
            .map_err(|_| "analyze timed out".to_string())?;
        match result {
            Ok(rows) if rows.rows.len() == GROUP_LIMIT => Ok(Outcome::Accepted),
            Ok(rows) => Err(format!("analyze returned {} groups", rows.rows.len())),
            Err(SearchError::Unavailable) => Ok(Outcome::Rejected),
            Err(error) => Err(format!("analyze: {error}")),
        }
    }
}

impl Client for Retrieve {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            if self.sequence.is_multiple_of(ANALYZE_EVERY) {
                self.analyze().await
            } else {
                self.keys().await
            }
        })
    }
}
