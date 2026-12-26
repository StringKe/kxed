use crate::state_machine::StateMachineError;
use crate::state_machine::StateMachineTables;
use crate::state_machine::core::{
    AfterTransitionEvent, AfterTransitionHook, EventKey, FireOptions, StateKey, TransitionOutcome,
};
use crate::state_machine::runtime::{BoundMachine, TypedRecord, run_hooks};
use crate::state_machine::store::{CreateResult, SqlStateMachineStore};
use serde::Serialize;
use serde::de::DeserializeOwned;

impl<S, E, C> BoundMachine<S, E, C>
where
    S: StateKey,
    E: EventKey,
    C: Serialize + DeserializeOwned + Clone + Send + Sync + 'static,
{
    fn require_sql_tables(&self) -> Result<&StateMachineTables, StateMachineError> {
        self.sql_tables.as_ref().ok_or_else(|| {
            StateMachineError::Unsupported(
                "SQL transaction API requires StateMachineHandle backed by SqlStateMachineStore"
                    .to_owned(),
            )
        })
    }

    /// 在外部 SeaORM 事务内创建实例。
    #[cfg_attr(
        docsrs,
        doc(cfg(any(
            feature = "state-machine-sql",
            all(feature = "state-machine", feature = "seaorm")
        )))
    )]
    pub async fn create_in_tx(
        &self,
        tx: &sea_orm::DatabaseTransaction,
        entity_id: impl Into<String>,
        data: C,
    ) -> Result<TypedRecord<S, C>, StateMachineError> {
        let tables = self.require_sql_tables()?;
        let entity_id = entity_id.into();
        let record = self.initial_record(&entity_id, &data)?;
        let res = SqlStateMachineStore::create_on_with_tables(tx, tables, &record).await?;
        match res {
            CreateResult::Created(created) => self.decode_record(created),
            CreateResult::AlreadyExists(_) => Err(StateMachineError::AlreadyExists {
                machine: self.definition.name().to_owned(),
                entity_id,
            }),
        }
    }

    /// 在外部 SeaORM 事务内加载实例。
    #[cfg_attr(
        docsrs,
        doc(cfg(any(
            feature = "state-machine-sql",
            all(feature = "state-machine", feature = "seaorm")
        )))
    )]
    pub async fn load_in_tx(
        &self,
        tx: &sea_orm::DatabaseTransaction,
        entity_id: &str,
    ) -> Result<Option<TypedRecord<S, C>>, StateMachineError> {
        let tables = self.require_sql_tables()?;
        let raw = SqlStateMachineStore::load_on_with_tables(
            tx,
            tables,
            self.definition.name(),
            entity_id,
        )
        .await?;
        raw.map(|record| self.decode_record(record)).transpose()
    }

    /// 在外部 SeaORM 事务内执行状态转移，确保与业务表写入同提交/同回滚；异步回调由返回的 [`PendingTxTransition`] 在事务提交后执行。
    #[cfg_attr(
        docsrs,
        doc(cfg(any(
            feature = "state-machine-sql",
            all(feature = "state-machine", feature = "seaorm")
        )))
    )]
    pub async fn fire_in_tx(
        &self,
        tx: &sea_orm::DatabaseTransaction,
        entity_id: &str,
        event: E,
        options: FireOptions<C>,
    ) -> Result<PendingTxTransition<S, E, C>, StateMachineError> {
        let tables = self.require_sql_tables()?;
        let machine = self.definition.name();
        if let Some(idem_key) = options.idempotency_key.as_deref()
            && let Some(replayed) = SqlStateMachineStore::find_by_idempotency_on_with_tables(
                tx, tables, machine, entity_id, idem_key,
            )
            .await?
        {
            let outcome = self.outcome_from_replay(replayed, &event)?;
            return Ok(PendingTxTransition {
                outcome,
                hook_event: None,
                hooks: Vec::new(),
            });
        }
        let current =
            self.load_in_tx(tx, entity_id)
                .await?
                .ok_or_else(|| StateMachineError::NotFound {
                    machine: machine.to_owned(),
                    entity_id: entity_id.to_owned(),
                })?;
        let prepared = self.prepare_commit(&current, event, options).await?;
        let commit_res =
            SqlStateMachineStore::compare_and_swap_on_with_tables(tx, tables, &prepared.request)
                .await?;
        let finalized = self.finalize_commit(commit_res, prepared)?;
        Ok(PendingTxTransition {
            outcome: finalized.outcome,
            hook_event: finalized.hook_event,
            hooks: self.definition.after_hooks().to_vec(),
        })
    }
}

/// 在外部 SQL 事务中已完成持久化、等待事务提交后触发异步回调的句柄。
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "state-machine-sql",
        all(feature = "state-machine", feature = "seaorm")
    )))
)]
pub struct PendingTxTransition<S, E, C> {
    outcome: TransitionOutcome<S, E, C>,
    hook_event: Option<AfterTransitionEvent<S, E, C>>,
    hooks: Vec<AfterTransitionHook<S, E, C>>,
}

impl<S, E, C> PendingTxTransition<S, E, C>
where
    S: Clone,
    E: Clone,
    C: Clone,
{
    /// 查看本次转移结果。
    pub fn outcome(&self) -> &TransitionOutcome<S, E, C> {
        &self.outcome
    }

    /// 在外部事务 `commit()` 成功后执行注册的后置异步回调并返回转移结果。
    pub async fn run_hooks(self) -> Result<TransitionOutcome<S, E, C>, StateMachineError> {
        if let Some(event) = self.hook_event {
            run_hooks(&self.hooks, event).await?;
        }
        Ok(self.outcome)
    }
}
