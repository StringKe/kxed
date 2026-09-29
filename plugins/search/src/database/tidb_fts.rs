//! TiDB 全文检索（`FULLTEXT INDEX ... WITH PARSER`、`fts_match_word`）只在部分 TiDB Cloud 部署可用，
//! 自建 TiDB 只解析语法。每个索引用与正式查询同形的语句探测，失败的索引回退 `LIKE`。

use crate::condition::column;
use crate::{IndexSchema, SearchError};
use kxed_plugin_seaorm::sea_orm::sea_query::{Alias, Condition, Expr, ExprTrait, Order, Query};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, DbErr};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const PROBE_TEXT: &str = "kxed";
/// 探测失败也可能来自 TiFlash 暂时不可用，失败结果过期后重新探测；成功结果一直有效。
const RETRY_AFTER: Duration = Duration::from_secs(600);

#[derive(Default)]
pub(super) struct FullTextProbes {
    known: Mutex<HashMap<String, Probe>>,
}

#[derive(Clone, Copy)]
struct Probe {
    available: bool,
    at: Instant,
}

impl FullTextProbes {
    /// 连接类错误不缓存，按 `Unavailable` 返回；语句被拒绝才判定为不支持。
    pub(super) async fn available(
        &self,
        db: &DatabaseConnection,
        schema: &IndexSchema,
    ) -> Result<bool, SearchError> {
        let fields = schema.searchable_fields();
        if fields.is_empty() {
            return Ok(false);
        }
        let key = probe_key(schema);
        if let Some(probe) = self.lock().get(&key) {
            if probe.available || probe.at.elapsed() < RETRY_AFTER {
                return Ok(probe.available);
            }
        }
        let (matched, rank) = matching(schema.table(), fields, PROBE_TEXT);
        let mut statement = Query::select();
        statement
            .expr(Expr::val(1))
            .from(Alias::new(schema.table()))
            .cond_where(Condition::all().add(matched));
        if let Some(rank) = rank {
            statement.order_by_expr(rank, Order::Desc);
        }
        statement.limit(1);
        let available = match db.query_one(&statement).await {
            Ok(_) => true,
            Err(DbErr::Exec(_) | DbErr::Query(_)) => false,
            Err(error) => return Err(SearchError::database("search full-text probe", &error)),
        };
        tracing::info!(
            index = schema.index(),
            available,
            "search probed TiDB full-text support"
        );
        let probe = Probe {
            available,
            at: Instant::now(),
        };
        self.lock().insert(key, probe);
        Ok(available)
    }

    /// 至少探测过一个索引且全部可用时才对外声明全文与相关度。
    pub(super) fn all_available(&self) -> bool {
        let known = self.lock();
        !known.is_empty() && known.values().all(|probe| probe.available)
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Probe>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn probe_key(schema: &IndexSchema) -> String {
    let mut key = schema.table().to_owned();
    for field in schema.searchable_fields() {
        key.push('\u{1f}');
        key.push_str(field);
    }
    key
}

/// 每列一次 `fts_match_word(text, column)`，任一列命中即匹配（与 MySQL 自然语言模式同为 OR 语义），
/// 各列 BM25 分数之和作为相关度。查询文本作为参数绑定。
pub(super) fn matching(table: &str, fields: &[String], text: &str) -> (Expr, Option<Expr>) {
    let calls: Vec<Expr> = fields
        .iter()
        .map(|field| {
            Expr::cust_with_exprs(
                "fts_match_word(?, ?)",
                [Expr::val(text.to_owned()), column(table, field)],
            )
        })
        .collect();
    let matched = calls
        .iter()
        .cloned()
        .fold(Condition::any(), |any, call| any.add(call));
    let rank = calls.into_iter().reduce(|sum, call| sum.add(call));
    (matched.into(), rank)
}

#[cfg(test)]
mod tests {
    use crate::{DatabaseEngine, Engine, IndexSchema, Scope, SearchEngine, SearchRequest};
    use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, Database, DatabaseConnection};
    use kxed_plugin_seaorm::SqlDialect;
    use std::sync::Arc;

    const TABLE: &str = "kxed_search_fts_notes";

    fn schema() -> IndexSchema {
        IndexSchema::new("notes", TABLE, "id")
            .searchable(["title"])
            .filterable(["tenant_id"])
    }

    async fn fill(db: &DatabaseConnection) {
        let statements = [
            format!("DROP TABLE IF EXISTS {TABLE}"),
            format!("CREATE TABLE {TABLE} (id BIGINT PRIMARY KEY, tenant_id BIGINT NOT NULL, title VARCHAR(128) NOT NULL)"),
            format!("INSERT INTO {TABLE} VALUES (1, 1, 'Rust search'), (2, 1, 'Cooking'), (3, 2, 'Rust tenants')"),
        ];
        for statement in statements {
            db.execute_unprepared(&statement).await.unwrap();
        }
    }

    async fn assert_falls_back_to_like(db: Arc<DatabaseConnection>, dialect: SqlDialect) {
        let engine = DatabaseEngine::new(db, dialect);
        let request = SearchRequest::new(Scope::tenant("tenant_id", 1)).text("RUST");
        let hits = engine.search(&schema(), &request).await.unwrap();
        assert_eq!(hits.keys, ["1"]);
        assert!(!engine.full_text_available(&schema()).await.unwrap());
        assert!(!engine.caps().full_text);
        assert!(!engine.caps().relevance);
    }

    /// SQLite 没有 `fts_match_word`，以 TiDB 方言运行即走探测失败回退 `LIKE` 的路径。
    #[tokio::test]
    async fn rejected_probe_falls_back_to_like() {
        let db = Arc::new(Database::connect("sqlite::memory:").await.unwrap());
        fill(&db).await;
        assert_falls_back_to_like(db, SqlDialect::TiDb).await;
    }

    #[tokio::test]
    #[ignore = "requires KXED_TEST_SEARCH_DATABASE_URL pointing to an isolated TiDB without full-text search"]
    async fn tidb_without_full_text_falls_back_to_like() {
        let url = std::env::var("KXED_TEST_SEARCH_DATABASE_URL")
            .expect("set KXED_TEST_SEARCH_DATABASE_URL");
        let db = Arc::new(Database::connect(url).await.unwrap());
        let dialect = kxed_plugin_seaorm::dialect(&*db).await.unwrap();
        assert_eq!(
            dialect,
            SqlDialect::TiDb,
            "this scenario needs a TiDB database"
        );
        fill(&db).await;
        assert_falls_back_to_like(db.clone(), dialect).await;
        db.execute_unprepared(&format!("DROP TABLE {TABLE}"))
            .await
            .unwrap();
    }
}
