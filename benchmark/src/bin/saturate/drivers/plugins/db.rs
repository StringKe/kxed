use super::{repository, yielded};
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::plugin::PluginManager;
use kxed::plugins::seaorm::sea_orm::{ConnectionTrait, DbErr, TransactionTrait};
use kxed::plugins::seaorm::{DatabaseConnection, SeaOrmPlugin};
use kxed::serde_json::json;
use std::time::Duration;

const POOL: u32 = 256;
const ACQUIRE_TIMEOUT: Duration = Duration::from_millis(100);
const HOLD: Duration = Duration::from_millis(250);

/// 每个事务持有连接 250ms，1024 个调用方让 256 条连接始终借满；等待超过 100ms acquire 期限的借用以
/// `ConnectionAcquire` 结束，这是池的有界拒绝。
async fn transaction(connection: &DatabaseConnection) -> Result<Outcome, String> {
    let txn = match connection.begin().await {
        Ok(txn) => txn,
        Err(DbErr::ConnectionAcquire(_)) => return Ok(Outcome::Rejected),
        Err(error) => return Err(format!("begin: {error}")),
    };
    txn.execute_unprepared("SELECT 1")
        .await
        .map_err(|error| format!("SELECT 1: {error}"))?;
    tokio::time::sleep(HOLD).await;
    txn.commit()
        .await
        .map_err(|error| format!("commit: {error}"))?;
    Ok(Outcome::Accepted)
}

pub(crate) async fn seaorm_pool(window: Duration) -> Result<Report, String> {
    let repository = repository(&[
        ("database.url", json!("sqlite::memory:")),
        ("database.max_connections", json!(POOL)),
        ("database.min_connections", json!(POOL)),
        (
            "database.acquire_timeout",
            json!(format!("{}ms", ACQUIRE_TIMEOUT.as_millis())),
        ),
    ])?;
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(repository)
        .map_err(|error| error.to_string())?;
    manager
        .register(SeaOrmPlugin::new())
        .map_err(|error| error.to_string())?;
    manager.boot().await.map_err(|error| error.to_string())?;
    let connection = manager
        .app_state()
        .require::<DatabaseConnection>()
        .map_err(|error| error.to_string())?;
    let load = {
        let connection = connection.clone();
        move || -> LoadFuture {
            let connection = connection.clone();
            Box::pin(async move { yielded(transaction(&connection).await).await })
        }
    };
    let probe = {
        let connection = connection.clone();
        async move {
            let txn = connection
                .begin()
                .await
                .map_err(|error| format!("recovered begin: {error}"))?;
            txn.execute_unprepared("SELECT 1")
                .await
                .map_err(|error| format!("recovered SELECT 1: {error}"))?;
            txn.commit()
                .await
                .map_err(|error| format!("recovered commit: {error}"))
        }
    };
    // 被接纳的事务至多等满 acquire 期限再持有 250ms；被拒的借用恰好等满 acquire 期限。
    let plan = Plan {
        concurrency: 1_024,
        p99_limit: ACQUIRE_TIMEOUT + HOLD + Duration::from_millis(150),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    let shutdown = manager.shutdown().await.map_err(|error| error.to_string());
    let report = report?;
    shutdown.map(|()| report)
}
