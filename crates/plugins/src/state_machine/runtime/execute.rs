use crate::state_machine::StateMachineError;
use crate::state_machine::core::{EventKey, FireOptions, StateKey, TransitionOutcome};
use crate::state_machine::runtime::{BoundMachine, TypedRecord, run_hooks, with_timeout};
use crate::state_machine::store::{CreateResult, HistoryQuery, TransitionRecord};
use serde::Serialize;
use serde::de::DeserializeOwned;

impl<S, E, C> BoundMachine<S, E, C>
where
    S: StateKey,
    E: EventKey,
    C: Serialize + DeserializeOwned + Clone + Send + Sync + 'static,
{
    /// 创建新实例（初始版本为 0）；若实例已存在则返回 [`StateMachineError::AlreadyExists`]。
    pub async fn create(
        &self,
        entity_id: impl Into<String>,
        data: C,
    ) -> Result<TypedRecord<S, C>, StateMachineError> {
        let started = std::time::Instant::now();
        let entity_id = entity_id.into();
        let record = self.initial_record(&entity_id, &data)?;
        let res = with_timeout(self.backend_timeout, self.store.create_if_absent(&record)).await?;
        match res {
            CreateResult::Created(created) => {
                let decoded = self.decode_record(created)?;
                self.observe_created(&decoded, started);
                Ok(decoded)
            }
            CreateResult::AlreadyExists(_) => Err(StateMachineError::AlreadyExists {
                machine: self.definition.name().to_owned(),
                entity_id,
            }),
        }
    }

    /// 幂等创建实例：不存在则以初始状态创建，已存在则直接返回当前快照。
    pub async fn create_if_absent(
        &self,
        entity_id: impl Into<String>,
        data: C,
    ) -> Result<TypedRecord<S, C>, StateMachineError> {
        let started = std::time::Instant::now();
        let entity_id = entity_id.into();
        let record = self.initial_record(&entity_id, &data)?;
        let res = with_timeout(self.backend_timeout, self.store.create_if_absent(&record)).await?;
        match res {
            CreateResult::Created(r) => {
                let decoded = self.decode_record(r)?;
                self.observe_created(&decoded, started);
                Ok(decoded)
            }
            CreateResult::AlreadyExists(r) => self.decode_record(r),
        }
    }

    /// 加载实例当前状态快照。
    pub async fn load(
        &self,
        entity_id: &str,
    ) -> Result<Option<TypedRecord<S, C>>, StateMachineError> {
        let machine = self.definition.name();
        let raw = with_timeout(self.backend_timeout, self.store.load(machine, entity_id)).await?;
        raw.map(|record| self.decode_record(record)).transpose()
    }

    /// 触发一次状态转移：依次执行幂等查重、转移规则校验、守卫校验、CAS 落盘与异步后置回调。
    pub async fn fire(
        &self,
        entity_id: &str,
        event: E,
        options: FireOptions<C>,
    ) -> Result<TransitionOutcome<S, E, C>, StateMachineError> {
        let started = std::time::Instant::now();
        let machine = self.definition.name();
        let actor_snap = options.actor.clone();
        let has_idem = options.idempotency_key.is_some();
        let event_name = event.as_str().to_owned();
        if let Some(idem_key) = options.idempotency_key.as_deref() {
            if let Some(replayed) = with_timeout(
                self.backend_timeout,
                self.store.find_by_idempotency(machine, entity_id, idem_key),
            )
            .await?
            {
                let outcome = self.outcome_from_replay(replayed, &event)?;
                self.observe_transition(&outcome, actor_snap.as_deref(), true, started);
                return Ok(outcome);
            }
        }
        let current = match self.load(entity_id).await? {
            Some(record) => record,
            None => {
                self.observe_rejected(entity_id, None, &event_name, actor_snap.as_deref(), started);
                return Err(StateMachineError::NotFound {
                    machine: machine.to_owned(),
                    entity_id: entity_id.to_owned(),
                });
            }
        };
        let from_snap = current.state.as_str().to_owned();
        let prepared = match self.prepare_commit(&current, event, options).await {
            Ok(prepared) => prepared,
            Err(error) => {
                self.observe_rejected(
                    entity_id,
                    Some(&from_snap),
                    &event_name,
                    actor_snap.as_deref(),
                    started,
                );
                return Err(error);
            }
        };
        let commit_res = with_timeout(
            self.backend_timeout,
            self.store.compare_and_swap(&prepared.request),
        )
        .await?;
        let finalized = match self.finalize_commit(commit_res, prepared) {
            Ok(finalized) => finalized,
            Err(error) => {
                self.observe_rejected(
                    entity_id,
                    Some(&from_snap),
                    &event_name,
                    actor_snap.as_deref(),
                    started,
                );
                return Err(error);
            }
        };
        if let Some(event) = finalized.hook_event {
            run_hooks(self.definition.after_hooks(), event).await?;
        }
        self.observe_transition(&finalized.outcome, actor_snap.as_deref(), has_idem, started);
        Ok(finalized.outcome)
    }

    /// 查询实体的转移历史记录（按版本号倒序）。
    pub async fn history(
        &self,
        entity_id: &str,
        limit: usize,
        before_version: Option<u64>,
    ) -> Result<Vec<TransitionRecord>, StateMachineError> {
        let mut query = HistoryQuery::new(self.definition.name(), entity_id, limit);
        if let Some(before) = before_version {
            query = query.before_version(before);
        }
        Ok(with_timeout(self.backend_timeout, self.store.history(&query)).await?)
    }
}
