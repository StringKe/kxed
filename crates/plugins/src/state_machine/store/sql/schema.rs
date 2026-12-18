use super::codec::unavailable;
use crate::seaorm::lock_for_ddl_named;
use crate::seaorm::sql::indexes::{self, Index};
use crate::seaorm::sql::MYSQL_OPTIONS;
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
    let mut index = Index::new(
        transitions,
        tables.transitions_idem_index(),
        "machine, entity_id, idempotency_key",
    );
    index.unique = true;
    let probe_instances = format!(
        "SELECT machine, entity_id, state, version, data, created_at, updated_at FROM {instances} WHERE 1 = 0"
    );
    let probe_transitions = format!(
        "SELECT machine, entity_id, version, from_state, to_state, event, actor, idempotency_key, metadata, data, occurred_at FROM {transitions} WHERE 1 = 0"
    );
    let probes = [probe_instances.as_str(), probe_transitions.as_str()];
    if indexes::current(database, &probes, std::slice::from_ref(&index))
        .await
        .map_err(unavailable)?
    {
        return Ok(());
    }
    let backend = database.get_database_backend();
    if backend != DbBackend::Postgres {
        return create(database, backend, tables, &index).await;
    }
    let transaction = database.begin().await.map_err(unavailable)?;
    let lock_name = format!("state_machine:{instances}");
    lock_for_ddl_named(&transaction, &lock_name)
        .await
        .map_err(unavailable)?;
    create(&transaction, backend, tables, &index).await?;
    transaction.commit().await.map_err(unavailable)
}

async fn create(
    database: &impl ConnectionTrait,
    backend: DbBackend,
    tables: &StateMachineTables,
    index: &Index<'_>,
) -> Result<(), StoreError> {
    let instances = &tables.instances;
    let transitions = &tables.transitions;
    let (text, options, inline) = if backend == DbBackend::MySql {
        ("MEDIUMTEXT", MYSQL_OPTIONS, index.inline())
    } else {
        ("TEXT", "", String::new())
    };
    let statements = [
        format!(
            "CREATE TABLE IF NOT EXISTS {instances} (
    machine VARCHAR(128) NOT NULL,
    entity_id VARCHAR(128) NOT NULL,
    state VARCHAR(128) NOT NULL,
    version BIGINT NOT NULL,
    data {text} NOT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (machine, entity_id)
){options}"
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {transitions} (
    machine VARCHAR(128) NOT NULL,
    entity_id VARCHAR(128) NOT NULL,
    version BIGINT NOT NULL,
    from_state VARCHAR(128) NOT NULL,
    to_state VARCHAR(128) NOT NULL,
    event VARCHAR(128) NOT NULL,
    actor VARCHAR(128) NULL,
    idempotency_key VARCHAR(128) NULL,
    metadata {text} NOT NULL,
    data {text} NOT NULL,
    occurred_at BIGINT NOT NULL,
    PRIMARY KEY (machine, entity_id, version){inline}
){options}"
        ),
    ];
    crate::seaorm::sql::execute_statements(database, &statements)
        .await
        .map_err(unavailable)?;
    indexes::ensure(database, std::slice::from_ref(index))
        .await
        .map_err(unavailable)
}
