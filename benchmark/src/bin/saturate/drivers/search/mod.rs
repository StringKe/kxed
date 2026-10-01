mod engine;
mod model;
mod outbox;
mod query;

pub(in crate::drivers) use outbox::outbox_batches;
pub(in crate::drivers) use query::query_limits;

use crate::run::Outcome;
use kxed::plugins::seaorm::sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection,
};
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

fn accepted<T>(result: Result<T, SearchError>, what: &str) -> Result<Outcome, String> {
    result
        .map(|_| Outcome::Accepted)
        .map_err(|error| format!("{what} was refused: {error}"))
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

/// 被拒后让出执行权，否则立即返回的拒绝路径会占满 worker。
async fn yielded(outcome: Result<Outcome, String>) -> Result<Outcome, String> {
    if matches!(outcome, Ok(Outcome::Rejected)) {
        tokio::task::yield_now().await;
    }
    outcome
}
