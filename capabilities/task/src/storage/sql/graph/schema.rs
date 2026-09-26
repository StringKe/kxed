use super::TaskStoreError;
use crate::storage::sql::driver::Driver;
use sea_orm::ConnectionTrait;

pub(in crate::storage::sql) async fn migrate(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
) -> Result<(), TaskStoreError> {
    let dialect = driver.dialect();
    let binary = dialect.binary;
    let key = dialect.graph_key;
    let options = dialect.table_options;
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS kxed_task_graphs (
            namespace VARCHAR(128) NOT NULL,
            root_id VARCHAR(32) NOT NULL,
            root_incarnation VARCHAR(32) NOT NULL,
            format_version BIGINT NOT NULL,
            mode BIGINT NOT NULL,
            child_kind BIGINT NOT NULL,
            child_identity VARCHAR(512) NOT NULL,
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
            PRIMARY KEY (namespace, root_id, root_incarnation)
        ){options}"
        ))
        .await
        .map_err(crate::storage::backend::unavailable)?;
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS kxed_task_graph_children (
            namespace VARCHAR(128) NOT NULL,
            root_id VARCHAR(32) NOT NULL,
            root_incarnation VARCHAR(32) NOT NULL,
            format_version BIGINT NOT NULL,
            ordinal BIGINT NOT NULL,
            child_key {key} NOT NULL,
            task_id VARCHAR(32) NOT NULL,
            task_incarnation VARCHAR(32) NOT NULL,
            input_digest VARCHAR(64) NOT NULL,
            PRIMARY KEY (namespace, root_id, root_incarnation, ordinal),
            UNIQUE (namespace, root_id, root_incarnation, child_key),
            UNIQUE (namespace, task_id, task_incarnation)
        ){options}"
        ))
        .await
        .map_err(crate::storage::backend::unavailable)?;
    Ok(())
}
