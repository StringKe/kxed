use super::SqlStateMachineStore;
use crate::state_machine::store::sql::codec::{
    decode_transition, serialize_json, to_i64, unavailable,
};
use crate::state_machine::store::{
    CommitRequest, CommitResult, CreateResult, HistoryQuery, MachineRecord, StateMachineStore,
    StoreError, StoreFuture, TransitionRecord,
};
use crate::state_machine::StateMachineTables;
use sea_orm::sea_query::{Expr, ExprTrait, Order, Query};
use sea_orm::{ConnectionTrait, TransactionTrait};

impl SqlStateMachineStore {
    /// 在指定连接或事务上按幂等键查询历史转移记录（默认表名）。
    pub async fn find_by_idempotency_on(
        conn: &impl ConnectionTrait,
        machine: &str,
        entity_id: &str,
        key: &str,
    ) -> Result<Option<TransitionRecord>, StoreError> {
        Self::find_by_idempotency_on_with_tables(
            conn,
            &StateMachineTables::default(),
            machine,
            entity_id,
            key,
        )
        .await
    }

    /// 在指定连接或事务上按幂等键查询历史转移记录（自定义表名）。
    pub async fn find_by_idempotency_on_with_tables(
        conn: &impl ConnectionTrait,
        tables: &StateMachineTables,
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
            .from(tables.transitions.clone())
            .and_where(Expr::col("machine").eq(machine))
            .and_where(Expr::col("entity_id").eq(entity_id))
            .and_where(Expr::col("idempotency_key").eq(key))
            .to_owned();
        let Some(row) = conn.query_one(&select).await.map_err(unavailable)? else {
            return Ok(None);
        };
        decode_transition(&row).map(Some)
    }

    /// 在指定连接或事务上查询转移历史（默认表名，按版本号倒序）。
    pub async fn history_on(
        conn: &impl ConnectionTrait,
        query: &HistoryQuery,
    ) -> Result<Vec<TransitionRecord>, StoreError> {
        Self::history_on_with_tables(conn, &StateMachineTables::default(), query).await
    }

    /// 在指定连接或事务上查询转移历史（自定义表名，按版本号倒序）。
    pub async fn history_on_with_tables(
        conn: &impl ConnectionTrait,
        tables: &StateMachineTables,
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
            .from(tables.transitions.clone())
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
        Box::pin(async move {
            Self::load_on_with_tables(&self.database, &self.tables, machine, entity_id).await
        })
    }

    fn create_if_absent<'a>(
        &'a self,
        record: &'a MachineRecord,
    ) -> StoreFuture<'a, Result<CreateResult, StoreError>> {
        Box::pin(
            async move { Self::create_on_with_tables(&self.database, &self.tables, record).await },
        )
    }

    fn compare_and_swap<'a>(
        &'a self,
        request: &'a CommitRequest,
    ) -> StoreFuture<'a, Result<CommitResult, StoreError>> {
        Box::pin(async move {
            let txn = self.database.begin().await.map_err(unavailable)?;
            let outcome =
                Self::compare_and_swap_on_with_tables(&txn, &self.tables, request).await?;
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
        Box::pin(
            async move { Self::history_on_with_tables(&self.database, &self.tables, query).await },
        )
    }

    fn find_by_idempotency<'a>(
        &'a self,
        machine: &'a str,
        entity_id: &'a str,
        key: &'a str,
    ) -> StoreFuture<'a, Result<Option<TransitionRecord>, StoreError>> {
        Box::pin(async move {
            Self::find_by_idempotency_on_with_tables(
                &self.database,
                &self.tables,
                machine,
                entity_id,
                key,
            )
            .await
        })
    }
}

pub(super) async fn insert_transition(
    conn: &impl ConnectionTrait,
    tables: &StateMachineTables,
    t: &TransitionRecord,
) -> Result<(), StoreError> {
    let insert = Query::insert()
        .into_table(tables.transitions.clone())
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
