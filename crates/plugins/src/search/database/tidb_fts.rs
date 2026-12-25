//! TiDB 全文检索（`FULLTEXT INDEX ... WITH PARSER`、`fts_match_word`）只在部分 TiDB Cloud 部署可用，自建 TiDB 只解析语法。每个索引用与正式查询同形的语句探测，失败的索引回退 `LIKE`。

use crate::seaorm::ErrorCause;
use crate::seaorm::sea_orm::sea_query::{Alias, Condition, Expr, ExprTrait, Order, Query};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, DbErr};
use crate::search::condition::column;
use crate::search::{IndexSchema, SearchError};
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
    /// 连接类与暂时性错误不缓存，按 `Unavailable` 返回；语句被确定性拒绝才判定为不支持。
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
        let available = verdict(db.query_one(&statement).await.map(drop))?;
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

/// 探测语句的结论：连接类与暂时性错误不是判定，交给调用方按 `Unavailable` 处理，不写缓存。
fn verdict(probed: Result<(), DbErr>) -> Result<bool, SearchError> {
    match probed {
        Ok(()) => Ok(true),
        Err(error @ (DbErr::Exec(_) | DbErr::Query(_))) => {
            let cause = ErrorCause::of(&error);
            if cause.connection || cause.transient {
                return Err(SearchError::database("search full-text probe", &error));
            }
            Ok(false)
        }
        Err(error) => Err(SearchError::database("search full-text probe", &error)),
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

/// 每列一次 `fts_match_word(text, column)`，任一列命中即匹配（与 MySQL 自然语言模式同为 OR 语义），各列 BM25 分数之和作为相关度。查询文本作为参数绑定。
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
    use super::verdict;
    use crate::seaorm::SqlDialect;
    use crate::seaorm::sea_orm::{
        ConnectionTrait, Database, DatabaseConnection, DbErr, RuntimeErr, sqlx,
    };
    use crate::search::{
        DatabaseEngine, Engine, IndexSchema, Scope, SearchEngine, SearchError, SearchRequest,
    };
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
            format!(
                "CREATE TABLE {TABLE} (id BIGINT PRIMARY KEY, tenant_id BIGINT NOT NULL, title VARCHAR(128) NOT NULL)"
            ),
            format!(
                "INSERT INTO {TABLE} VALUES (1, 1, 'Rust search'), (2, 1, 'Cooking'), (3, 2, 'Rust tenants')"
            ),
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
        assert!(!engine.is_full_text_available(&schema()).await.unwrap());
        assert!(!engine.capabilities().full_text);
        assert!(!engine.capabilities().relevance);
    }

    /// SQLite 没有 `fts_match_word`，以 TiDB 方言运行即走探测失败回退 `LIKE` 的路径。
    #[tokio::test]
    async fn rejected_probe_falls_back_to_like() {
        let db = Arc::new(Database::connect("sqlite::memory:").await.unwrap());
        fill(&db).await;
        assert_falls_back_to_like(db, SqlDialect::TiDb).await;
    }

    /// 执行期断连被 SeaORM 包成 `Query`：按 `Unavailable` 返回、不判定为不支持；语句被拒才判定为不支持。
    #[test]
    fn a_connection_failure_during_the_probe_is_not_a_verdict() {
        let reset = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
        let dropped = DbErr::Query(RuntimeErr::SqlxError(Arc::new(sqlx::Error::Io(reset))));
        assert_eq!(verdict(Err(dropped)), Err(SearchError::Unavailable));
        let rejected = DbErr::Query(RuntimeErr::Internal(
            "no such function: fts_match_word".into(),
        ));
        assert_eq!(verdict(Err(rejected)), Ok(false));
        assert_eq!(verdict(Ok(())), Ok(true));
    }

    #[tokio::test]
    #[ignore = "requires KXED_TEST_SEARCH_DATABASE_URL pointing to an isolated TiDB without full-text search"]
    async fn tidb_without_full_text_falls_back_to_like() {
        let url = std::env::var("KXED_TEST_SEARCH_DATABASE_URL")
            .expect("set KXED_TEST_SEARCH_DATABASE_URL");
        let db = Arc::new(Database::connect(url).await.unwrap());
        let dialect = crate::seaorm::dialect(&*db).await.unwrap();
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

    const HITS: &str = "kxed_search_fts_hits";

    /// MySQL 上用同名存储函数代替 TiDB Cloud 的 `fts_match_word`（返回出现次数），验证生成语句、参数绑定、多列 OR 与相关度排序能在真实服务端执行；TiDB Cloud 的真实分词与 BM25 语义不在此证明。
    #[tokio::test]
    #[ignore = "requires KXED_TEST_SEARCH_DATABASE_URL pointing to an isolated MySQL test database"]
    async fn full_text_hits_rank_and_bind_through_fts_match_word() {
        let url = std::env::var("KXED_TEST_SEARCH_DATABASE_URL")
            .expect("set KXED_TEST_SEARCH_DATABASE_URL");
        let db = Arc::new(Database::connect(url).await.unwrap());
        let dialect = crate::seaorm::dialect(&*db).await.unwrap();
        assert_eq!(
            dialect,
            SqlDialect::MySql,
            "this scenario needs a MySQL database"
        );
        let setup = [
            "DROP FUNCTION IF EXISTS fts_match_word".to_owned(),
            "CREATE FUNCTION fts_match_word(q VARCHAR(255), c VARCHAR(1024)) RETURNS DOUBLE DETERMINISTIC NO SQL RETURN (CHAR_LENGTH(LOWER(c)) - CHAR_LENGTH(REPLACE(LOWER(c), LOWER(q), ''))) / GREATEST(CHAR_LENGTH(q), 1)".to_owned(),
            format!("DROP TABLE IF EXISTS {HITS}"),
            format!("CREATE TABLE {HITS} (id BIGINT PRIMARY KEY, tenant_id BIGINT NOT NULL, title VARCHAR(128) NOT NULL, body VARCHAR(256) NOT NULL)"),
            format!("INSERT INTO {HITS} VALUES (1, 1, 'Rust search', ''), (2, 1, 'Rust rust notes', ''), (3, 1, 'Cooking', 'rust in the body'), (4, 1, 'Gardening', ''), (5, 2, 'Rust tenants', ''), (6, 1, 'O''Reilly books', '')"),
        ];
        for statement in &setup {
            db.execute_unprepared(statement).await.unwrap();
        }
        let schema = IndexSchema::new("hits", HITS, "id")
            .searchable(["title", "body"])
            .filterable(["tenant_id"]);
        let engine = DatabaseEngine::new(db.clone(), SqlDialect::TiDb);
        assert!(engine.is_full_text_available(&schema).await.unwrap());
        assert!(engine.capabilities().full_text);
        assert!(engine.capabilities().relevance);

        let request = SearchRequest::new(Scope::tenant("tenant_id", 1)).text("rust");
        let hits = engine.search(&schema, &request).await.unwrap();
        assert_eq!(
            hits.keys.first().map(String::as_str),
            Some("2"),
            "{:?}",
            hits.keys
        );
        let mut rest = hits.keys[1..].to_vec();
        rest.sort();
        assert_eq!(rest, ["1", "3"]);

        let quoted = SearchRequest::new(Scope::tenant("tenant_id", 1)).text("O'Reilly");
        let hits = engine.search(&schema, &quoted).await.unwrap();
        assert_eq!(hits.keys, ["6"]);

        for statement in [
            format!("DROP TABLE {HITS}"),
            "DROP FUNCTION fts_match_word".to_owned(),
        ] {
            db.execute_unprepared(&statement).await.unwrap();
        }
    }
}
