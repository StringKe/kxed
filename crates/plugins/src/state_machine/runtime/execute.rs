use crate::state_machine::core::{
    AfterTransitionEvent, EventKey, FireOptions, GuardCtx, StateKey, TransitionOutcome,
};
use crate::state_machine::runtime::{
    run_hooks, with_timeout, BoundMachine, FinalizedCommit, PreparedCommit, TypedRecord,
};
use crate::state_machine::store::{
    now_unix_ms, CommitRequest, CommitResult, CreateResult, HistoryQuery, MachineRecord,
    TransitionRecord,
};
use crate::state_machine::StateMachineError;
use serde::de::DeserializeOwned;
use serde::Serialize;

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
        let entity_id = entity_id.into();
        let record = self.initial_record(&entity_id, &data)?;
        let res = with_timeout(self.backend_timeout, self.store.create_if_absent(&record)).await?;
        match res {
            CreateResult::Created(created) => self.decode_record(created),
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
        let entity_id = entity_id.into();
        let record = self.initial_record(&entity_id, &data)?;
        let res = with_timeout(self.backend_timeout, self.store.create_if_absent(&record)).await?;
        match res {
            CreateResult::Created(r) | CreateResult::AlreadyExists(r) => self.decode_record(r),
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
        let machine = self.definition.name();
        if let Some(idem_key) = options.idempotency_key.as_deref() {
            if let Some(replayed) = with_timeout(
                self.backend_timeout,
                self.store.find_by_idempotency(machine, entity_id, idem_key),
            )
            .await?
            {
                return self.outcome_from_replay(replayed, &event);
            }
        }
        let current = self
            .load(entity_id)
            .await?
            .ok_or_else(|| StateMachineError::NotFound {
                machine: machine.to_owned(),
                entity_id: entity_id.to_owned(),
            })?;
        let prepared = self.prepare_commit(&current, event, options).await?;
        let commit_res = with_timeout(
            self.backend_timeout,
            self.store.compare_and_swap(&prepared.request),
        )
        .await?;
        let finalized = self.finalize_commit(commit_res, prepared)?;
        if let Some(event) = finalized.hook_event {
            run_hooks(self.definition.after_hooks(), event).await?;
        }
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

    pub(super) fn initial_record(
        &self,
        entity_id: &str,
        data: &C,
    ) -> Result<MachineRecord, StateMachineError> {
        let now = now_unix_ms();
        let data_json =
            serde_json::to_value(data).map_err(|e| StateMachineError::Codec(e.to_string()))?;
        Ok(MachineRecord {
            machine: self.definition.name().to_owned(),
            entity_id: entity_id.to_owned(),
            state: self.definition.initial().as_str().to_owned(),
            version: 0,
            data: data_json,
            created_at_unix_ms: now,
            updated_at_unix_ms: now,
        })
    }

    pub(super) fn decode_record(
        &self,
        record: MachineRecord,
    ) -> Result<TypedRecord<S, C>, StateMachineError> {
        let state = S::from_str(&record.state).ok_or_else(|| StateMachineError::UnknownState {
            machine: record.machine.clone(),
            state: record.state.clone(),
        })?;
        let data: C = serde_json::from_value(record.data)
            .map_err(|e| StateMachineError::Codec(e.to_string()))?;
        Ok(TypedRecord {
            machine: record.machine,
            entity_id: record.entity_id,
            state,
            version: record.version,
            data,
            created_at_unix_ms: record.created_at_unix_ms,
            updated_at_unix_ms: record.updated_at_unix_ms,
        })
    }

    pub(super) async fn prepare_commit(
        &self,
        current: &TypedRecord<S, C>,
        event: E,
        options: FireOptions<C>,
    ) -> Result<PreparedCommit<S, E, C>, StateMachineError> {
        let machine = self.definition.name();
        if let Some(expected) = options.expected_version {
            if expected != current.version {
                return Err(StateMachineError::VersionConflict {
                    machine: machine.to_owned(),
                    entity_id: current.entity_id.clone(),
                    expected,
                    actual: current.version,
                });
            }
        }
        let rule = self
            .definition
            .find_rule(&current.state, &event)
            .ok_or_else(|| StateMachineError::InvalidTransition {
                machine: machine.to_owned(),
                entity_id: current.entity_id.clone(),
                from: current.state.as_str().to_owned(),
                event: event.as_str().to_owned(),
            })?;
        if let Some(guard) = &rule.guard {
            let guard_ctx = GuardCtx {
                machine,
                entity_id: &current.entity_id,
                from: &current.state,
                event: &event,
                to: &rule.to,
                version: current.version,
                data: &current.data,
                actor: options.actor.as_deref(),
                metadata: &options.metadata,
            };
            if let Err(reason) = (guard)(guard_ctx).await {
                return Err(StateMachineError::GuardRejected {
                    machine: machine.to_owned(),
                    entity_id: current.entity_id.clone(),
                    from: current.state.as_str().to_owned(),
                    event: event.as_str().to_owned(),
                    reason,
                });
            }
        }
        let expected_version = options.expected_version.unwrap_or(current.version);
        let next_version = expected_version.saturating_add(1);
        let now = now_unix_ms();
        let next_data = options.next_data.unwrap_or_else(|| current.data.clone());
        let next_data_json = serde_json::to_value(&next_data)
            .map_err(|e| StateMachineError::Codec(e.to_string()))?;
        let next_record = MachineRecord {
            machine: machine.to_owned(),
            entity_id: current.entity_id.clone(),
            state: rule.to.as_str().to_owned(),
            version: next_version,
            data: next_data_json.clone(),
            created_at_unix_ms: current.created_at_unix_ms,
            updated_at_unix_ms: now,
        };
        let transition = TransitionRecord {
            machine: machine.to_owned(),
            entity_id: current.entity_id.clone(),
            version: next_version,
            from_state: current.state.as_str().to_owned(),
            to_state: rule.to.as_str().to_owned(),
            event: event.as_str().to_owned(),
            actor: options.actor.clone(),
            idempotency_key: options.idempotency_key,
            metadata: options.metadata.clone(),
            data: next_data_json,
            occurred_at_unix_ms: now,
        };
        Ok(PreparedCommit {
            from: current.state.clone(),
            to: rule.to.clone(),
            event,
            data: next_data,
            actor: options.actor,
            metadata: options.metadata,
            request: CommitRequest {
                expected_version,
                next_record,
                transition,
            },
        })
    }

    pub(super) fn finalize_commit(
        &self,
        result: CommitResult,
        prepared: PreparedCommit<S, E, C>,
    ) -> Result<FinalizedCommit<S, E, C>, StateMachineError> {
        match result {
            CommitResult::Committed(record) => {
                let outcome = TransitionOutcome {
                    machine: record.machine.clone(),
                    entity_id: record.entity_id.clone(),
                    from: prepared.from.clone(),
                    to: prepared.to.clone(),
                    event: prepared.event.clone(),
                    version: record.version,
                    data: prepared.data.clone(),
                    occurred_at_unix_ms: record.updated_at_unix_ms,
                    idempotent_replay: false,
                };
                let hook_event = AfterTransitionEvent {
                    machine: record.machine,
                    entity_id: record.entity_id,
                    from: prepared.from,
                    to: prepared.to,
                    event: prepared.event,
                    version: record.version,
                    data: prepared.data,
                    actor: prepared.actor,
                    metadata: prepared.metadata,
                    occurred_at_unix_ms: record.updated_at_unix_ms,
                    idempotent_replay: false,
                };
                Ok(FinalizedCommit {
                    outcome,
                    hook_event: Some(hook_event),
                })
            }
            CommitResult::IdempotentReplay(replayed) => Ok(FinalizedCommit {
                outcome: self.outcome_from_replay(replayed, &prepared.event)?,
                hook_event: None,
            }),
            CommitResult::NotFound => Err(StateMachineError::NotFound {
                machine: prepared.request.next_record.machine,
                entity_id: prepared.request.next_record.entity_id,
            }),
            CommitResult::VersionConflict { actual } => Err(StateMachineError::VersionConflict {
                machine: prepared.request.next_record.machine,
                entity_id: prepared.request.next_record.entity_id,
                expected: prepared.request.expected_version,
                actual,
            }),
        }
    }

    pub(super) fn outcome_from_replay(
        &self,
        record: TransitionRecord,
        requested_event: &E,
    ) -> Result<TransitionOutcome<S, E, C>, StateMachineError> {
        if record.event != requested_event.as_str() {
            return Err(StateMachineError::IdempotencyConflict {
                machine: record.machine,
                entity_id: record.entity_id,
                key: record.idempotency_key.unwrap_or_default(),
                recorded_event: record.event,
                requested_event: requested_event.as_str().to_owned(),
            });
        }
        let from =
            S::from_str(&record.from_state).ok_or_else(|| StateMachineError::UnknownState {
                machine: record.machine.clone(),
                state: record.from_state.clone(),
            })?;
        let to = S::from_str(&record.to_state).ok_or_else(|| StateMachineError::UnknownState {
            machine: record.machine.clone(),
            state: record.to_state.clone(),
        })?;
        let event = E::from_str(&record.event).ok_or_else(|| {
            StateMachineError::Codec(format!(
                "unknown event `{}` in transition log",
                record.event
            ))
        })?;
        let data: C = serde_json::from_value(record.data)
            .map_err(|e| StateMachineError::Codec(e.to_string()))?;
        Ok(TransitionOutcome {
            machine: record.machine,
            entity_id: record.entity_id,
            from,
            to,
            event,
            version: record.version,
            data,
            occurred_at_unix_ms: record.occurred_at_unix_ms,
            idempotent_replay: true,
        })
    }
}
