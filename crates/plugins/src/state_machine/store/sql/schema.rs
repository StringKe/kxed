use super::codec::unavailable;
use crate::seaorm::{lock_for_ddl_named, schema_current};
use crate::state_machine::store::StoreError;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, TransactionTrait};

/// 幂等创建状态机实例表与转移历史表；PostgreSQL 下通过 advisory lock 串行化并发 DDL。
pub(super) async fn migrate(database: &DatabaseConnection) -> Result<(), StoreError> {
    let probes = [
        "SELECT machine, entity_id, state, version, data, created_at, updated_at FROM kxed_sm_instances WHERE 1 = 0",
        "SELECT machine, entity_id, version, from_state, to_state, event, actor, idempotency_key, metadata, data, occurred_at FROM kxed_sm_transitions WHERE 1 = 0",
    ];
    let indexes = ["kxed_sm_transitions_idem"];
    if schema_current(database, &probes, &indexes)
        .await
        .map_err(unavailable)?
    {
        return Ok(());
    }
    let backend = database.get_database_backend();
    if backend != DbBackend::Postgres {
        return create(database, backend).await;
    }
    let transaction = database.begin().await.map_err(unavailable)?;
    lock_for_ddl_named(&transaction, "state_machine")
        .await
        .map_err(unavailable)?;
    create(&transaction, backend).await?;
    transaction.commit().await.map_err(unavailable)
}

async fn create(database: &impl ConnectionTrait, backend: DbBackend) -> Result<(), StoreError> {
    let instances = match backend {
        DbBackend::MySql => {
            "CREATE TABLE IF NOT EXISTS kxed_sm_instances (
    machine VARCHAR(128) NOT NULL,
    entity_id VARCHAR(128) NOT NULL,
    state VARCHAR(128) NOT NULL,
    version BIGINT NOT NULL,
    data MEDIUMTEXT NOT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (machine, entity_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
        }
        _ => {
            "CREATE TABLE IF NOT EXISTS kxed_sm_instances (
    machine VARCHAR(128) NOT NULL,
    entity_id VARCHAR(128) NOT NULL,
    state VARCHAR(128) NOT NULL,
    version BIGINT NOT NULL,
    data TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (machine, entity_id)
)"
        }
    };
    let transitions = match backend {
        DbBackend::MySql => {
            "CREATE TABLE IF NOT EXISTS kxed_sm_transitions (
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
    UNIQUE INDEX kxed_sm_transitions_idem (machine, entity_id, idempotency_key)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
        }
        _ => {
            "CREATE TABLE IF NOT EXISTS kxed_sm_transitions (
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
        }
    };
    for stmt in [instances, transitions] {
        database
            .execute_unprepared(stmt)
            .await
            .map_err(unavailable)?;
    }
    if backend != DbBackend::MySql {
        database
            .execute_unprepared(
                "CREATE UNIQUE INDEX IF NOT EXISTS kxed_sm_transitions_idem ON kxed_sm_transitions (machine, entity_id, idempotency_key)",
            )
            .await
            .map_err(unavailable)?;
    }
    Ok(())
}
