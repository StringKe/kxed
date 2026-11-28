//! 基于 SeaORM 的状态机存储适配器，支持独立连接与外部数据库事务协同。

mod codec;
mod schema;

use crate::state_machine::store::sql::codec::{
    decode_instance, decode_transition, serialize_json, to_i64, unavailable,
};
use crate::state_machine::store::{
    CommitRequest, CommitResult, CreateResult, HistoryQuery, MachineRecord, StateMachineStore,
    StoreError, StoreFuture, TransitionRecord,
};
use sea_orm::sea_query::{Expr, ExprTrait, OnConflict, Order, Query};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DbBackend, Statement,
    TransactionTrait,
};

const INSTANCES_TABLE: &str = "kxed_sm_instances";
const TRANSITIONS_TABLE: &str = "kxed_sm_transitions";

/// 基于 SeaORM（SQLite / PostgreSQL / MySQL）的状态机存储适配器。
#[derive(Clone)]
pub struct SqlStateMachineStore {
    database: DatabaseConnection,
}

impl std::fmt::Debug for SqlStateMachineStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SqlStateMachineStore")
            .field("backend", &self.database.get_database_backend())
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
        Ok(Self { database })
    }

    /// 幂等初始化状态机实例表与转移历史表。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), StoreError> {
        schema::migrate(database).await
    }

    /// 返回底层数据库连接句柄，便于业务开启外部事务后复用同一连接池。
    pub fn database(&self) -> &DatabaseConnection {
        &self.database
    }

    /// 在指定连接或外部 [`sea_orm::DatabaseTransaction`] 上读取状态机实例。
    pub async fn load_on(
        conn: &impl ConnectionTrait,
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
            .from(INSTANCES_TABLE)
            .and_where(Expr::col("machine").eq(machine))
            .and_where(Expr::col("entity_id").eq(entity_id))
            .to_owned();
        let Some(row) = conn.query_one(&select).await.map_err(unavailable)? else {
            return Ok(None);
        };
        decode_instance(&row).map(Some)
    }

    /// 在指定连接或外部事务上创建实例（已存在时返回当前记录）。
    pub async fn create_on(
        conn: &impl ConnectionTrait,
        record: &MachineRecord,
    ) -> Result<CreateResult, StoreError> {
        let data_json = serialize_json(&record.data)?;
        let version = to_i64(record.version)?;
        let backend = conn.get_database_backend();
        let result = if backend == DbBackend::MySql {
            let stmt = Statement::from_sql_and_values(
                DbBackend::MySql,
                "INSERT IGNORE INTO kxed_sm_instances (machine, entity_id, state, version, data, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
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
                .into_table(INSTANCES_TABLE)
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
        let existing = Self::load_on(conn, &record.machine, &record.entity_id)
            .await?
            .ok_or_else(|| {
                StoreError::Unavailable("instance disappeared during create_if_absent".to_owned())
            })?;
        Ok(CreateResult::AlreadyExists(existing))
    }

    /// 在指定事务或连接上执行幂等检查、乐观锁 CAS 更新与审计记录写入。
    pub async fn compare_and_swap_on(
        conn: &impl ConnectionTrait,
        request: &CommitRequest,
    ) -> Result<CommitResult, StoreError> {
        let machine = &request.next_record.machine;
        let entity_id = &request.next_record.entity_id;
        if let Some(idem_key) = &request.transition.idempotency_key {
            if let Some(existing) =
                Self::find_by_idempotency_on(conn, machine, entity_id, idem_key).await?
            {
                return Ok(CommitResult::IdempotentReplay(existing));
            }
        }
        let next_data = serialize_json(&request.next_record.data)?;
        let update = Query::update()
            .table(INSTANCES_TABLE)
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
            return match Self::load_on(conn, machine, entity_id).await? {
                None => Ok(CommitResult::NotFound),
                Some(current) => Ok(CommitResult::VersionConflict {
                    actual: current.version,
                }),
            };
        }
        insert_transition(conn, &request.transition).await?;
        Ok(CommitResult::Committed(request.next_record.clone()))
    }

    /// 在指定连接或事务上按幂等键查询历史转移记录。
    pub async fn find_by_idempotency_on(
        conn: &impl ConnectionTrait,
        machine: &str,
        entity_id: &str,
        key: &str,
    ) -> Result<Option<TransitionRecord>, StoreError> {
        let select = Query::select()
            .columns([
                "machine",
                "entity_id",
                "version",
                "from_state",
                "to_state",
                "event",
                "actor",
                "idempotency_key",
                "metadata",
                "data",
                "occurred_at",
            ])
            .from(TRANSITIONS_TABLE)
            .and_where(Expr::col("machine").eq(machine))
            .and_where(Expr::col("entity_id").eq(entity_id))
            .and_where(Expr::col("idempotency_key").eq(key))
            .to_owned();
        let Some(row) = conn.query_one(&select).await.map_err(unavailable)? else {
            return Ok(None);
        };
        decode_transition(&row).map(Some)
    }

    /// 在指定连接或事务上查询转移历史（按版本号倒序）。
    pub async fn history_on(
        conn: &impl ConnectionTrait,
        query: &HistoryQuery,
    ) -> Result<Vec<TransitionRecord>, StoreError> {
        let mut select = Query::select();
        select
            .columns([
                "machine",
                "entity_id",
                "version",
                "from_state",
                "to_state",
                "event",
                "actor",
                "idempotency_key",
                "metadata",
                "data",
                "occurred_at",
            ])
            .from(TRANSITIONS_TABLE)
            .and_where(Expr::col("machine").eq(query.machine.as_str()))
            .and_where(Expr::col("entity_id").eq(query.entity_id.as_str()));
        if let Some(before) = query.before_version {
            select.and_where(Expr::col("version").lt(to_i64(before)?));
        }
        select
            .order_by("version", Order::Desc)
            .limit(u64::try_from(query.limit).unwrap_or(1000));
        let rows = conn.query_all(&select).await.map_err(unavailable)?;
        rows.iter().map(decode_transition).collect()
    }
}

impl StateMachineStore for SqlStateMachineStore {
    fn load<'a>(
        &'a self,
        machine: &'a str,
        entity_id: &'a str,
    ) -> StoreFuture<'a, Result<Option<MachineRecord>, StoreError>> {
        Box::pin(async move { Self::load_on(&self.database, machine, entity_id).await })
    }

    fn create_if_absent<'a>(
        &'a self,
        record: &'a MachineRecord,
    ) -> StoreFuture<'a, Result<CreateResult, StoreError>> {
        Box::pin(async move { Self::create_on(&self.database, record).await })
    }

    fn compare_and_swap<'a>(
        &'a self,
        request: &'a CommitRequest,
    ) -> StoreFuture<'a, Result<CommitResult, StoreError>> {
        Box::pin(async move {
            let txn = self.database.begin().await.map_err(unavailable)?;
            let outcome = Self::compare_and_swap_on(&txn, request).await?;
            if matches!(outcome, CommitResult::Committed(_)) {
                txn.commit().await.map_err(unavailable)?;
            } else {
                let _ = txn.rollback().await;
            }
            Ok(outcome)
        })
    }

    fn history<'a>(
        &'a self,
        query: &'a HistoryQuery,
    ) -> StoreFuture<'a, Result<Vec<TransitionRecord>, StoreError>> {
        Box::pin(async move { Self::history_on(&self.database, query).await })
    }

    fn find_by_idempotency<'a>(
        &'a self,
        machine: &'a str,
        entity_id: &'a str,
        key: &'a str,
    ) -> StoreFuture<'a, Result<Option<TransitionRecord>, StoreError>> {
        Box::pin(async move {
            Self::find_by_idempotency_on(&self.database, machine, entity_id, key).await
        })
    }
}

async fn insert_transition(
    conn: &impl ConnectionTrait,
    t: &TransitionRecord,
) -> Result<(), StoreError> {
    let insert = Query::insert()
        .into_table(TRANSITIONS_TABLE)
        .columns([
            "machine",
            "entity_id",
            "version",
            "from_state",
            "to_state",
            "event",
            "actor",
            "idempotency_key",
            "metadata",
            "data",
            "occurred_at",
        ])
        .values_panic([
            t.machine.clone().into(),
            t.entity_id.clone().into(),
            to_i64(t.version)?.into(),
            t.from_state.clone().into(),
            t.to_state.clone().into(),
            t.event.clone().into(),
            t.actor.clone().into(),
            t.idempotency_key.clone().into(),
            serialize_json(&t.metadata)?.into(),
            serialize_json(&t.data)?.into(),
            t.occurred_at_unix_ms.into(),
        ])
        .to_owned();
    conn.execute(&insert).await.map_err(unavailable)?;
    Ok(())
}
