use super::codec::unavailable;
use crate::seaorm::{lock_for_ddl_named, schema_current};
use crate::state_machine::store::StoreError;
use crate::state_machine::StateMachineTables;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, TransactionTrait};

/// 幂等创建状态机实例表与转移历史表；PostgreSQL 下通过 advisory lock 串行化并发 DDL。
pub(super) async fn migrate(
    database: &DatabaseConnection,
    tables: &StateMachineTables,
) -> Result<(), StoreError> {
    tables
        .validate()
        .map_err(|error| StoreError::Unavailable(error.to_string()))?;
    let instances = &tables.instances;
    let transitions = &tables.transitions;
    let idem_idx = tables.transitions_idem_index();
    let probe_instances = format!(
        "SELECT machine, entity_id, state, version, data, created_at, updated_at FROM {instances} WHERE 1 = 0"
    );
    let probe_transitions = format!(
        "SELECT machine, entity_id, version, from_state, to_state, event, actor, idempotency_key, metadata, data, occurred_at FROM {transitions} WHERE 1 = 0"
    );
    let probes = [probe_instances.as_str(), probe_transitions.as_str()];
    let indexes = [idem_idx.as_str()];
    if schema_current(database, &probes, &indexes)
        .await
        .map_err(unavailable)?
    {
        return Ok(());
    }
    let backend = database.get_database_backend();
    if backend != DbBackend::Postgres {
        return create(database, backend, tables, &idem_idx).await;
    }
    let transaction = database.begin().await.map_err(unavailable)?;
    let lock_name = format!("state_machine:{instances}");
    lock_for_ddl_named(&transaction, &lock_name)
        .await
        .map_err(unavailable)?;
    create(&transaction, backend, tables, &idem_idx).await?;
    transaction.commit().await.map_err(unavailable)
}

async fn create(
    database: &impl ConnectionTrait,
    backend: DbBackend,
    tables: &StateMachineTables,
    idem_idx: &str,
) -> Result<(), StoreError> {
    let instances = &tables.instances;
    let transitions = &tables.transitions;
    let instances_sql = match backend {
        DbBackend::MySql => format!(
            "CREATE TABLE IF NOT EXISTS {instances} (
    machine VARCHAR(128) NOT NULL,
    entity_id VARCHAR(128) NOT NULL,
    state VARCHAR(128) NOT NULL,
    version BIGINT NOT NULL,
    data MEDIUMTEXT NOT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (machine, entity_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
        ),
        _ => format!(
            "CREATE TABLE IF NOT EXISTS {instances} (
    machine VARCHAR(128) NOT NULL,
    entity_id VARCHAR(128) NOT NULL,
    state VARCHAR(128) NOT NULL,
    version BIGINT NOT NULL,
    data TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (machine, entity_id)
)"
        ),
    };
    let transitions_sql = match backend {
        DbBackend::MySql => format!(
            "CREATE TABLE IF NOT EXISTS {transitions} (
    machine VARCHAR(128) NOT NULL,
    entity_id VARCHAR(128) NOT NULL,
    version BIGINT NOT NULL,
    from_state VARCHAR(128) NOT NULL,
    to_state VARCHAR(128) NOT NULL,
    event VARCHAR(128) NOT NULL,
    actor VARCHAR(128) NULL,
    idempotency_key VARCHAR(128) NULL,
    metadata MEDIUMTEXT NOT NULL,
    data MEDIUMTEXT NOT NULL,
    occurred_at BIGINT NOT NULL,
    PRIMARY KEY (machine, entity_id, version),
    UNIQUE INDEX {idem_idx} (machine, entity_id, idempotency_key)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
        ),
        _ => format!(
            "CREATE TABLE IF NOT EXISTS {transitions} (
    machine VARCHAR(128) NOT NULL,
    entity_id VARCHAR(128) NOT NULL,
    version BIGINT NOT NULL,
    from_state VARCHAR(128) NOT NULL,
    to_state VARCHAR(128) NOT NULL,
    event VARCHAR(128) NOT NULL,
    actor VARCHAR(128) NULL,
    idempotency_key VARCHAR(128) NULL,
    metadata TEXT NOT NULL,
    data TEXT NOT NULL,
    occurred_at BIGINT NOT NULL,
    PRIMARY KEY (machine, entity_id, version)
)"
        ),
    };
    for stmt in [&instances_sql, &transitions_sql] {
        database
            .execute_unprepared(stmt)
            .await
            .map_err(unavailable)?;
    }
    if backend != DbBackend::MySql {
        let idx_sql = format!(
            "CREATE UNIQUE INDEX IF NOT EXISTS {idem_idx} ON {transitions} (machine, entity_id, idempotency_key)"
        );
        database
            .execute_unprepared(&idx_sql)
            .await
            .map_err(unavailable)?;
    }
    Ok(())
}
