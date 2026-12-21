use super::codec::unavailable;
use crate::seaorm::lock_for_ddl_named;
use crate::seaorm::sql::comments::{
    self, column_comment, table_comment, CommentedColumn, CommentedIndex, TableComments,
};
use crate::seaorm::sql::indexes::{self, Index};
use crate::seaorm::sql::MYSQL_OPTIONS;
use crate::state_machine::store::StoreError;
use crate::state_machine::StateMachineTables;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, TransactionTrait};

const INSTANCES_TABLE_COMMENT: &str =
    "状态机实例当前状态：每个状态机实体一行，保存当前状态、乐观锁版本与业务数据";
const TRANSITIONS_TABLE_COMMENT: &str =
    "状态机转移流水：每行记录状态机实体一次成功转移的前后状态与数据快照";
const IDEM_INDEX_COMMENT: &str = "同一实体的同一个幂等键只允许成功转移一次";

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
    let dialect = crate::seaorm::dialect(database)
        .await
        .map_err(unavailable)?;
    let mut index = Index::new(
        transitions,
        tables.transitions_idem_index(),
        "machine, entity_id, idempotency_key",
    );
    index.unique = true;
    index.comment = Some(IDEM_INDEX_COMMENT);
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
        ensure_comments(database, dialect, tables, &index).await?;
        return Ok(());
    }
    let backend = database.get_database_backend();
    if backend != DbBackend::Postgres {
        create(database, backend, dialect, tables, &index).await?;
        return ensure_comments(database, dialect, tables, &index).await;
    }
    let transaction = database.begin().await.map_err(unavailable)?;
    let lock_name = format!("state_machine:{instances}");
    lock_for_ddl_named(&transaction, &lock_name)
        .await
        .map_err(unavailable)?;
    create(&transaction, backend, dialect, tables, &index).await?;
    ensure_comments(&transaction, dialect, tables, &index).await?;
    transaction.commit().await.map_err(unavailable)
}

/// 供 SeaORM 迁移条目在任意 [`ConnectionTrait`] 上幂等创建状态机表、索引与中文注释。
#[cfg(feature = "seaorm-migration")]
pub(super) async fn migrate_connection(
    database: &(impl ConnectionTrait + crate::seaorm::AsConnection),
    tables: &StateMachineTables,
) -> Result<(), StoreError> {
    tables
        .validate()
        .map_err(|error| StoreError::Unavailable(error.to_string()))?;
    let dialect = crate::seaorm::dialect(database)
        .await
        .map_err(unavailable)?;
    let mut index = Index::new(
        &tables.transitions,
        tables.transitions_idem_index(),
        "machine, entity_id, idempotency_key",
    );
    index.unique = true;
    index.comment = Some(IDEM_INDEX_COMMENT);
    create(
        database,
        database.get_database_backend(),
        dialect,
        tables,
        &index,
    )
    .await?;
    ensure_comments(database, dialect, tables, &index).await
}

/// 供 SeaORM 注释迁移条目在任意 [`ConnectionTrait`] 上补齐 MySQL / TiDB 中文注释。
#[cfg(feature = "seaorm-migration")]
pub(super) async fn ensure_comments_for_connection(
    database: &(impl ConnectionTrait + crate::seaorm::AsConnection),
    tables: &StateMachineTables,
) -> Result<(), StoreError> {
    tables
        .validate()
        .map_err(|error| StoreError::Unavailable(error.to_string()))?;
    let dialect = crate::seaorm::dialect(database)
        .await
        .map_err(unavailable)?;
    let mut index = Index::new(
        &tables.transitions,
        tables.transitions_idem_index(),
        "machine, entity_id, idempotency_key",
    );
    index.unique = true;
    index.comment = Some(IDEM_INDEX_COMMENT);
    ensure_comments(database, dialect, tables, &index).await
}

async fn ensure_comments(
    database: &impl ConnectionTrait,
    dialect: crate::seaorm::SqlDialect,
    tables: &StateMachineTables,
    index: &Index<'_>,
) -> Result<(), StoreError> {
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    let instances_columns = vec![
        CommentedColumn {
            name: "machine",
            definition: "VARCHAR(128) NOT NULL".into(),
            comment: "状态机名称",
        },
        CommentedColumn {
            name: "entity_id",
            definition: "VARCHAR(128) NOT NULL".into(),
            comment: "状态机实体标识",
        },
        CommentedColumn {
            name: "state",
            definition: "VARCHAR(128) NOT NULL".into(),
            comment: "实体当前所在状态名",
        },
        CommentedColumn {
            name: "version",
            definition: "BIGINT NOT NULL".into(),
            comment: "实例乐观锁版本号，每次转移递增",
        },
        CommentedColumn {
            name: "data",
            definition: "MEDIUMTEXT NOT NULL".into(),
            comment: "实例业务数据 JSON",
        },
        CommentedColumn {
            name: "created_at",
            definition: "BIGINT NOT NULL".into(),
            comment: "实例创建时刻，Unix 毫秒 UTC",
        },
        CommentedColumn {
            name: "updated_at",
            definition: "BIGINT NOT NULL".into(),
            comment: "实例最近更新时刻，Unix 毫秒 UTC",
        },
    ];
    let transition_columns = vec![
        CommentedColumn {
            name: "machine",
            definition: "VARCHAR(128) NOT NULL".into(),
            comment: "状态机名称",
        },
        CommentedColumn {
            name: "entity_id",
            definition: "VARCHAR(128) NOT NULL".into(),
            comment: "状态机实体标识",
        },
        CommentedColumn {
            name: "version",
            definition: "BIGINT NOT NULL".into(),
            comment: "本次转移后的实例版本号",
        },
        CommentedColumn {
            name: "from_state",
            definition: "VARCHAR(128) NOT NULL".into(),
            comment: "转移前所在状态名",
        },
        CommentedColumn {
            name: "to_state",
            definition: "VARCHAR(128) NOT NULL".into(),
            comment: "转移后所在状态名",
        },
        CommentedColumn {
            name: "event",
            definition: "VARCHAR(128) NOT NULL".into(),
            comment: "触发转移的事件名",
        },
        CommentedColumn {
            name: "actor",
            definition: "VARCHAR(128) NULL".into(),
            comment: "触发转移的操作人标识，NULL 表示系统触发",
        },
        CommentedColumn {
            name: "idempotency_key",
            definition: "VARCHAR(128) NULL".into(),
            comment: "转移幂等键，NULL 表示本次转移不做幂等约束",
        },
        CommentedColumn {
            name: "metadata",
            definition: "MEDIUMTEXT NOT NULL".into(),
            comment: "转移附加元数据 JSON",
        },
        CommentedColumn {
            name: "data",
            definition: "MEDIUMTEXT NOT NULL".into(),
            comment: "转移后实例数据快照 JSON",
        },
        CommentedColumn {
            name: "occurred_at",
            definition: "BIGINT NOT NULL".into(),
            comment: "转移发生时刻，Unix 毫秒 UTC",
        },
    ];
    let specs = [
        TableComments {
            table: &tables.instances,
            comment: INSTANCES_TABLE_COMMENT,
            columns: instances_columns,
            indexes: Vec::new(),
        },
        TableComments {
            table: &tables.transitions,
            comment: TRANSITIONS_TABLE_COMMENT,
            columns: transition_columns,
            indexes: vec![CommentedIndex {
                name: index.name.clone(),
                unique: true,
                columns: index.columns,
                comment: IDEM_INDEX_COMMENT,
            }],
        },
    ];
    for spec in &specs {
        comments::ensure(database, dialect, spec)
            .await
            .map_err(unavailable)?;
    }
    Ok(())
}

async fn create(
    database: &impl ConnectionTrait,
    backend: DbBackend,
    dialect: crate::seaorm::SqlDialect,
    tables: &StateMachineTables,
    index: &Index<'_>,
) -> Result<(), StoreError> {
    let instances = &tables.instances;
    let transitions = &tables.transitions;
    let mysql = dialect.is_mysql_family();
    let (text, options) = if backend == DbBackend::MySql {
        ("MEDIUMTEXT", MYSQL_OPTIONS)
    } else {
        ("TEXT", "")
    };
    let c = |comment: &str| column_comment(dialect, comment);
    let idx_inline = if mysql { index.inline() } else { String::new() };
    let statements = [
        format!(
            "CREATE TABLE IF NOT EXISTS {instances} (
    machine VARCHAR(128) NOT NULL{},
    entity_id VARCHAR(128) NOT NULL{},
    state VARCHAR(128) NOT NULL{},
    version BIGINT NOT NULL{},
    data {text} NOT NULL{},
    created_at BIGINT NOT NULL{},
    updated_at BIGINT NOT NULL{},
    PRIMARY KEY (machine, entity_id)
){options}{}",
            c("状态机名称"),
            c("状态机实体标识"),
            c("实体当前所在状态名"),
            c("实例乐观锁版本号，每次转移递增"),
            c("实例业务数据 JSON"),
            c("实例创建时刻，Unix 毫秒 UTC"),
            c("实例最近更新时刻，Unix 毫秒 UTC"),
            table_comment(dialect, INSTANCES_TABLE_COMMENT),
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {transitions} (
    machine VARCHAR(128) NOT NULL{},
    entity_id VARCHAR(128) NOT NULL{},
    version BIGINT NOT NULL{},
    from_state VARCHAR(128) NOT NULL{},
    to_state VARCHAR(128) NOT NULL{},
    event VARCHAR(128) NOT NULL{},
    actor VARCHAR(128) NULL{},
    idempotency_key VARCHAR(128) NULL{},
    metadata {text} NOT NULL{},
    data {text} NOT NULL{},
    occurred_at BIGINT NOT NULL{},
    PRIMARY KEY (machine, entity_id, version){idx_inline}
){options}{}",
            c("状态机名称"),
            c("状态机实体标识"),
            c("本次转移后的实例版本号"),
            c("转移前所在状态名"),
            c("转移后所在状态名"),
            c("触发转移的事件名"),
            c("触发转移的操作人标识，NULL 表示系统触发"),
            c("转移幂等键，NULL 表示本次转移不做幂等约束"),
            c("转移附加元数据 JSON"),
            c("转移后实例数据快照 JSON"),
            c("转移发生时刻，Unix 毫秒 UTC"),
            table_comment(dialect, TRANSITIONS_TABLE_COMMENT),
        ),
    ];
    crate::seaorm::sql::execute_statements(database, &statements)
        .await
        .map_err(unavailable)?;
    indexes::ensure(database, std::slice::from_ref(index))
        .await
        .map_err(unavailable)
}
