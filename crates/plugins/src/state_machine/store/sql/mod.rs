//! 基于 SeaORM 的状态机存储适配器，支持独立连接与外部数据库事务协同。

mod codec;
#[cfg(feature = "seaorm-migration")]
mod migration;
mod queries;
mod schema;

#[cfg(feature = "seaorm-migration")]
pub use migration::{state_machine_migrations, state_machine_migrations_with_tables};

use crate::state_machine::StateMachineTables;
use crate::state_machine::store::sql::codec::{
    decode_instance, serialize_json, to_i64, unavailable,
};
use crate::state_machine::store::{
    CommitRequest, CommitResult, CreateResult, MachineRecord, StoreError,
};
use kxed_core::database::TableNameError;
use queries::insert_transition;
use sea_orm::sea_query::{Expr, ExprTrait, OnConflict, Query};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DbBackend, Statement};

/// 基于 SeaORM（SQLite / PostgreSQL / MySQL）的状态机存储适配器。
#[derive(Clone)]
pub struct SqlStateMachineStore {
    database: DatabaseConnection,
    tables: StateMachineTables,
}

impl std::fmt::Debug for SqlStateMachineStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SqlStateMachineStore")
            .field("backend", &self.database.get_database_backend())
            .field("tables", &self.tables)
            .finish()
    }
}

impl SqlStateMachineStore {
    /// 基于已连接的 [`DatabaseConnection`] 构造 SQL 存储适配器。
    pub fn new(database: DatabaseConnection) -> Result<Self, StoreError> {
        if matches!(database.inner, DatabaseConnectionType::Disconnected) {
            return Err(StoreError::Unavailable(
                "state machine sql store needs a connected database".to_owned(),
            ));
        }
        Ok(Self {
            database,
            tables: StateMachineTables::default(),
        })
    }

    /// 绑定自定义物理表名（逐表覆写并校验合法性与互异性）。
    pub fn with_tables(mut self, tables: StateMachineTables) -> Result<Self, TableNameError> {
        tables.validate()?;
        self.tables = tables;
        Ok(self)
    }

    /// 按统一前缀生成状态机物理表名（`<prefix>_sm_instances` 与 `<prefix>_sm_transitions`）。
    pub fn with_table_prefix(self, prefix: impl AsRef<str>) -> Result<Self, TableNameError> {
        self.with_tables(StateMachineTables::with_prefix(prefix.as_ref())?)
    }

    /// 返回当前生效的物理表名配置。
    pub fn tables(&self) -> &StateMachineTables {
        &self.tables
    }

    /// 使用默认表名幂等初始化状态机实例表与转移历史表。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), StoreError> {
        schema::migrate(database, &StateMachineTables::default()).await
    }

    /// 使用自定义表名配置幂等初始化状态机实例表与转移历史表。
    pub async fn migrate_with_tables(
        database: &DatabaseConnection,
        tables: &StateMachineTables,
    ) -> Result<(), StoreError> {
        schema::migrate(database, tables).await
    }

    /// 使用当前 store 绑定的表名配置幂等执行建表迁移。
    pub async fn migrate_tables(&self) -> Result<(), StoreError> {
        schema::migrate(&self.database, &self.tables).await
    }

    /// 返回底层数据库连接句柄，便于业务开启外部事务后复用同一连接池。
    pub fn database(&self) -> &DatabaseConnection {
        &self.database
    }

    /// 在指定连接或外部 [`sea_orm::DatabaseTransaction`] 上读取状态机实例（默认表名）。
    pub async fn load_on(
        conn: &impl ConnectionTrait,
        machine: &str,
        entity_id: &str,
    ) -> Result<Option<MachineRecord>, StoreError> {
        Self::load_on_with_tables(conn, &StateMachineTables::default(), machine, entity_id).await
    }

    /// 在指定连接或外部事务上读取状态机实例（自定义表名）。
    pub async fn load_on_with_tables(
        conn: &impl ConnectionTrait,
        tables: &StateMachineTables,
        machine: &str,
        entity_id: &str,
    ) -> Result<Option<MachineRecord>, StoreError> {
        let select = Query::select()
            .columns([
                "machine",
                "entity_id",
                "state",
                "version",
                "data",
                "created_at",
                "updated_at",
            ])
            .from(tables.instances.clone())
            .and_where(Expr::col("machine").eq(machine))
            .and_where(Expr::col("entity_id").eq(entity_id))
            .to_owned();
        let Some(row) = conn.query_one(&select).await.map_err(unavailable)? else {
            return Ok(None);
        };
        decode_instance(&row).map(Some)
    }

    /// 在指定连接或外部事务上创建实例（默认表名，已存在时返回当前记录）。
    pub async fn create_on(
        conn: &impl ConnectionTrait,
        record: &MachineRecord,
    ) -> Result<CreateResult, StoreError> {
        Self::create_on_with_tables(conn, &StateMachineTables::default(), record).await
    }

    /// 在指定连接或外部事务上创建实例（自定义表名，已存在时返回当前记录）。
    pub async fn create_on_with_tables(
        conn: &impl ConnectionTrait,
        tables: &StateMachineTables,
        record: &MachineRecord,
    ) -> Result<CreateResult, StoreError> {
        let data_json = serialize_json(&record.data)?;
        let version = to_i64(record.version)?;
        let backend = conn.get_database_backend();
        let result = if backend == DbBackend::MySql {
            let sql = format!(
                "INSERT IGNORE INTO {} (machine, entity_id, state, version, data, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
                tables.instances
            );
            let stmt = Statement::from_sql_and_values(
                DbBackend::MySql,
                sql,
                [
                    record.machine.clone().into(),
                    record.entity_id.clone().into(),
                    record.state.clone().into(),
                    version.into(),
                    data_json.into(),
                    record.created_at_unix_ms.into(),
                    record.updated_at_unix_ms.into(),
                ],
            );
            conn.execute_raw(stmt).await.map_err(unavailable)?
        } else {
            let insert = Query::insert()
                .into_table(tables.instances.clone())
                .columns([
                    "machine",
                    "entity_id",
                    "state",
                    "version",
                    "data",
                    "created_at",
                    "updated_at",
                ])
                .values_panic([
                    record.machine.clone().into(),
                    record.entity_id.clone().into(),
                    record.state.clone().into(),
                    version.into(),
                    data_json.into(),
                    record.created_at_unix_ms.into(),
                    record.updated_at_unix_ms.into(),
                ])
                .on_conflict(
                    OnConflict::columns(["machine", "entity_id"])
                        .do_nothing()
                        .to_owned(),
                )
                .to_owned();
            conn.execute(&insert).await.map_err(unavailable)?
        };
        if result.rows_affected() == 1 {
            return Ok(CreateResult::Created(record.clone()));
        }
        let existing = Self::load_on_with_tables(conn, tables, &record.machine, &record.entity_id)
            .await?
            .ok_or_else(|| {
                StoreError::Unavailable("instance disappeared during create_if_absent".to_owned())
            })?;
        Ok(CreateResult::AlreadyExists(existing))
    }

    /// 在指定事务或连接上执行幂等检查、乐观锁 CAS 更新与审计记录写入（默认表名）。
    pub async fn compare_and_swap_on(
        conn: &impl ConnectionTrait,
        request: &CommitRequest,
    ) -> Result<CommitResult, StoreError> {
        Self::compare_and_swap_on_with_tables(conn, &StateMachineTables::default(), request).await
    }

    /// 在指定事务或连接上执行幂等检查、乐观锁 CAS 更新与审计记录写入（自定义表名）。
    pub async fn compare_and_swap_on_with_tables(
        conn: &impl ConnectionTrait,
        tables: &StateMachineTables,
        request: &CommitRequest,
    ) -> Result<CommitResult, StoreError> {
        let machine = &request.next_record.machine;
        let entity_id = &request.next_record.entity_id;
        if let Some(idem_key) = &request.transition.idempotency_key {
            if let Some(existing) =
                Self::find_by_idempotency_on_with_tables(conn, tables, machine, entity_id, idem_key)
                    .await?
            {
                return Ok(CommitResult::IdempotentReplay(existing));
            }
        }
        let next_data = serialize_json(&request.next_record.data)?;
        let update = Query::update()
            .table(tables.instances.clone())
            .value("state", request.next_record.state.clone())
            .value("version", to_i64(request.next_record.version)?)
            .value("data", next_data)
            .value("updated_at", request.next_record.updated_at_unix_ms)
            .and_where(Expr::col("machine").eq(machine.as_str()))
            .and_where(Expr::col("entity_id").eq(entity_id.as_str()))
            .and_where(Expr::col("version").eq(to_i64(request.expected_version)?))
            .to_owned();
        let affected = conn
            .execute(&update)
            .await
            .map_err(unavailable)?
            .rows_affected();
        if affected == 0 {
            return match Self::load_on_with_tables(conn, tables, machine, entity_id).await? {
                None => Ok(CommitResult::NotFound),
                Some(current) => Ok(CommitResult::VersionConflict {
                    actual: current.version,
                }),
            };
        }
        insert_transition(conn, tables, &request.transition).await?;
        Ok(CommitResult::Committed(request.next_record.clone()))
    }
}
