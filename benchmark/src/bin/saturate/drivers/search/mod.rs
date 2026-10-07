mod engine;
mod model;
mod outbox;
mod query;

pub(in crate::drivers) use outbox::outbox_batches;
pub(in crate::drivers) use query::query_limits;

use crate::run::Outcome;
use kxed::plugins::seaorm::sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbErr,
};
use kxed::plugins::seaorm::ErrorCause;
use kxed::plugins::search::SearchError;
use std::sync::Arc;
use tempfile::TempDir;

const CONNECTIONS: u32 = 16;

/// 文件库加 WAL，读写并发互不阻塞；连接池预热到上限，fd 基线才包含全部连接。
async fn database(dir: &TempDir) -> Result<Arc<DatabaseConnection>, String> {
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("search.db").display()
    );
    let mut options = ConnectOptions::new(url);
    options
        .max_connections(CONNECTIONS)
        .min_connections(CONNECTIONS)
        .sqlx_logging(false);
    let db = Database::connect(options)
        .await
        .map_err(|error| format!("sqlite connect: {error}"))?;
    db.execute_unprepared("PRAGMA journal_mode=WAL")
        .await
        .map_err(|error| format!("sqlite journal mode: {error}"))?;
    Ok(Arc::new(db))
}

/// SQLite 只有一个写者，8 路并发写偶尔等满 busy_timeout 得到 BUSY，search 把它归为 `Unavailable`；
/// 与连接池获取超时一样是有界拒绝，恢复探针排空后 pending 为 0 证明变更没有丢。
fn accepted<T>(result: Result<T, SearchError>, what: &str) -> Result<Outcome, String> {
    match result {
        Ok(_) => Ok(Outcome::Accepted),
        Err(SearchError::Unavailable) => Ok(Outcome::Rejected),
        Err(error) => Err(format!("{what} was refused: {error}")),
    }
}

/// 业务事务自己的语句遇到 BUSY 时同样按有界拒绝计，其余数据库错误仍是负载错误。
fn busy(error: &DbErr, what: &str) -> Result<Outcome, String> {
    let cause = ErrorCause::of(error);
    if cause.transient && !cause.connection {
        Ok(Outcome::Rejected)
    } else {
        Err(format!("{what}: {error}"))
    }
}

fn rejected<T>(result: Result<T, SearchError>, what: &str) -> Result<Outcome, String> {
    match result {
        Err(SearchError::InvalidRequest(_)) => Ok(Outcome::Rejected),
        Err(error) => Err(format!(
            "{what} failed with {error} instead of an invalid request"
        )),
        Ok(_) => Err(format!("{what} was accepted")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_retryable_refusals_count_as_bounded_rejections() {
        let unavailable = accepted(Err::<(), _>(SearchError::Unavailable), "x");
        assert!(matches!(unavailable, Ok(Outcome::Rejected)));
        assert!(matches!(accepted(Ok(()), "x"), Ok(Outcome::Accepted)));
        let broken = accepted(Err::<(), _>(SearchError::Engine("broken".into())), "x");
        assert!(broken.is_err());
        assert!(busy(&DbErr::Custom("not transient".into()), "update").is_err());
    }
}
