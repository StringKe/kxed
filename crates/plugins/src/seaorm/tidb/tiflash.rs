use super::TiDbMigrationTarget;
use crate::seaorm::connection::dialect::detect;
use kxed_core::audit::SqlDialect;
use kxed_core::database::validate_table_name;
use sea_orm::{ConnectionTrait, DbBackend, DbErr, Statement};

/// [`ensure_tiflash_replica`] 的执行结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TiFlashOutcome {
    /// 已在 TiDB 集群幂等执行 `ALTER TABLE <table> SET TIFLASH REPLICA <replicas>`。
    Applied { replicas: u8 },
    /// 当前连接非 TiDB（SQLite / PostgreSQL / MySQL），安全跳过。
    SkippedUnsupportedDialect,
    /// 当前 TiDB 集群无可用 TiFlash 节点（或无 `CLUSTER_INFO` 探测权限，如本地单机 playground），安全跳过。
    SkippedNoTiFlashNodes,
}

/// 幂等开启指定表的 TiFlash 列存副本。
/// - 非 TiDB 连接（SQLite / PostgreSQL / MySQL）：返回 `Ok(TiFlashOutcome::SkippedUnsupportedDialect)`；
/// - TiDB 下先查询 `information_schema.CLUSTER_INFO WHERE TYPE = 'tiflash'`，无节点时记录 info 日志并返回 `Ok(TiFlashOutcome::SkippedNoTiFlashNodes)`；
/// - 存在 TiFlash 节点时，执行 `ALTER TABLE \`<table>\` SET TIFLASH REPLICA <replicas>` 并返回 `Ok(TiFlashOutcome::Applied { replicas })`。
///
/// 支持直接传入 `&SchemaManager`、`&DatabaseConnection` 或 `&DatabaseTransaction`。
pub async fn ensure_tiflash_replica<T: TiDbMigrationTarget + ?Sized>(
    target: &T,
    table_name: &str,
    replicas: u8,
) -> Result<TiFlashOutcome, DbErr> {
    validate_table_name(table_name)
        .map_err(|err| DbErr::Custom(format!("invalid TiFlash table name: {err}")))?;
    let conn = target.tidb_connection();
    let dialect = detect(conn).await?;
    if dialect != SqlDialect::TiDb {
        return Ok(TiFlashOutcome::SkippedUnsupportedDialect);
    }
    if !has_tiflash_nodes(conn).await {
        tracing::info!(
            target: "kxed::seaorm::tidb",
            table = table_name,
            replicas,
            "skipping TiFlash replica: no TiFlash nodes detected in cluster"
        );
        return Ok(TiFlashOutcome::SkippedNoTiFlashNodes);
    }
    let sql = format!("ALTER TABLE `{table_name}` SET TIFLASH REPLICA {replicas}");
    conn.execute_unprepared(&sql).await?;
    tracing::info!(
        target: "kxed::seaorm::tidb",
        table = table_name,
        replicas,
        "applied TiFlash replica setting"
    );
    Ok(TiFlashOutcome::Applied { replicas })
}

async fn has_tiflash_nodes(conn: &impl ConnectionTrait) -> bool {
    let query = Statement::from_string(
        DbBackend::MySql,
        "SELECT COUNT(*) AS cnt FROM information_schema.CLUSTER_INFO WHERE TYPE = 'tiflash'",
    );
    match conn.query_one_raw(query).await {
        Ok(Some(row)) => row.try_get::<i64>("", "cnt").unwrap_or(0) > 0,
        Ok(None) => false,
        Err(err) => {
            tracing::warn!(
                target: "kxed::seaorm::tidb",
                error = %err,
                "failed to query information_schema.CLUSTER_INFO for TiFlash nodes; skipping replica setup"
            );
            false
        }
    }
}
