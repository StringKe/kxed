use super::TaskStoreError;
use crate::task::storage::sql::driver::Driver;
use crate::task::storage::sql::TaskTables;
use kxed_core::audit::{audit_column_definitions, ActorIdKind};
use sea_orm::ConnectionTrait;

pub(in crate::task::storage::sql) async fn migrate(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    let dialect = driver.dialect();
    let binary = dialect.binary;
    let key = dialect.graph_key;
    let options = dialect.table_options;
    let audit = audit_column_definitions(dialect.audit, kind);
    let graphs = tables.graphs.as_str();
    let children = tables.graph_children.as_str();
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS {graphs} (
            namespace VARCHAR(128) NOT NULL,
            root_id VARCHAR(32) NOT NULL,
            root_incarnation VARCHAR(32) NOT NULL,
            format_version BIGINT NOT NULL,
            mode BIGINT NOT NULL,
            child_kind BIGINT NOT NULL,
            child_name VARCHAR(512) NOT NULL,
            child_version BIGINT NOT NULL,
            child_result_bytes BIGINT NOT NULL,
            max_children BIGINT NOT NULL,
            max_bytes BIGINT NOT NULL,
            max_in_flight BIGINT NOT NULL,
            reorder_window BIGINT NOT NULL,
            cancelled_child_result {binary} NOT NULL,
            phase BIGINT NOT NULL,
            sealed BIGINT NOT NULL,
            emitted BIGINT NOT NULL,
            reserved_bytes BIGINT NOT NULL,
            mapper_state {binary},
            {audit},
            PRIMARY KEY (namespace, root_id, root_incarnation)
        ){options}"
        ))
        .await
        .map_err(crate::task::storage::backend::unavailable)?;
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS {children} (
            namespace VARCHAR(128) NOT NULL,
            root_id VARCHAR(32) NOT NULL,
            root_incarnation VARCHAR(32) NOT NULL,
            format_version BIGINT NOT NULL,
            ordinal BIGINT NOT NULL,
            child_key {key} NOT NULL,
            task_id VARCHAR(32) NOT NULL,
            task_incarnation VARCHAR(32) NOT NULL,
            input_digest VARCHAR(64) NOT NULL,
            {audit},
            PRIMARY KEY (namespace, root_id, root_incarnation, ordinal),
            UNIQUE (namespace, root_id, root_incarnation, child_key),
            UNIQUE (namespace, task_id, task_incarnation)
        ){options}"
        ))
        .await
        .map_err(crate::task::storage::backend::unavailable)?;
    Ok(())
}
