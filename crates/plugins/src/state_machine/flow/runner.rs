use super::definition::FlowDefinition;
use super::error::FlowError;
use super::machine::{Clock, machine_definition};
use super::model::{FlowData, FlowEvent, FlowSnapshot, Lease, RunStatus, StepStatus};
use crate::state_machine::store::now_unix_ms;
use crate::state_machine::{
    BoundMachine, FireOptions, StateMachineError, StateMachineHandle, TransitionRecord, TypedRecord,
};
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) const CAS_RETRIES: usize = 8;

/// 绑定了存储的分步骤流程执行器，可在多个进程里同时持有，同一运行同一时刻只有一个执行者。
#[derive(Clone)]
pub struct Flow {
    pub(super) def: Arc<FlowDefinition>,
    pub(super) machine: BoundMachine<RunStatus, FlowEvent, FlowData>,
    pub(super) clock: Clock,
}

impl StateMachineHandle {
    /// 把流程定义绑定到当前存储，返回执行器。
    pub fn flow(&self, definition: FlowDefinition) -> Result<Flow, FlowError> {
        let clock: Clock = Arc::new(now_unix_ms);
        let machine = self.bind(machine_definition(definition.name(), &clock)?);
        Ok(Flow {
            def: Arc::new(definition),
            machine,
            clock,
        })
    }
}

#[cfg(test)]
impl Flow {
    pub(super) fn with_clock(
        handle: &StateMachineHandle,
        definition: FlowDefinition,
        clock: Clock,
    ) -> Result<Flow, FlowError> {
        let machine = handle.bind(machine_definition(definition.name(), &clock)?);
        Ok(Flow {
            def: Arc::new(definition),
            machine,
            clock,
        })
    }
}

pub(super) fn is_contention(error: &StateMachineError) -> bool {
    matches!(
        error,
        StateMachineError::VersionConflict { .. }
            | StateMachineError::InvalidTransition { .. }
            | StateMachineError::GuardRejected { .. }
    )
}

impl Flow {
    pub fn name(&self) -> &str {
        self.def.name()
    }

    /// 创建一次运行，所有顶层步骤为待做。同一 `run_id` 重复调用返回已有记录。
    pub async fn create(&self, run_id: &str, input: Value) -> Result<FlowSnapshot, FlowError> {
        let steps = self
            .def
            .steps
            .iter()
            .map(|step| step.record(step.name.clone(), None))
            .collect();
        let data = FlowData {
            input,
            steps,
            lease: None,
            cancel_requested: false,
            error: None,
        };
        let rec = self.machine.create_if_absent(run_id, data).await?;
        Ok(self.snapshot(&rec))
    }

    /// 读取当前状态与全部步骤记录。
    pub async fn status(&self, run_id: &str) -> Result<Option<FlowSnapshot>, FlowError> {
        let rec = self.machine.load(run_id).await?;
        Ok(rec.map(|rec| self.snapshot(&rec)))
    }

    /// 读取状态流转审计，最新在前，包含续跑和取消的操作人。
    pub async fn history(
        &self,
        run_id: &str,
        limit: usize,
    ) -> Result<Vec<TransitionRecord>, FlowError> {
        Ok(self.machine.history(run_id, limit, None).await?)
    }

    /// 抢占执行权并从第一个未成功的步骤开始执行，直到成功、停在失败步骤或取消后返回。
    pub async fn run(&self, run_id: &str) -> Result<FlowSnapshot, FlowError> {
        let rec = self.load(run_id).await?;
        let token = new_token();
        match rec.state {
            RunStatus::Pending => {
                let mut data = rec.data.clone();
                data.lease = Some(self.new_lease(&token));
                self.fire_claim(run_id, FlowEvent::Claim, data, rec.version, &token)
                    .await?;
            }
            RunStatus::Running if self.expired(&rec.data) => {
                if let Some(stopped) = self.takeover(&rec, &token).await? {
                    return Ok(stopped);
                }
            }
            RunStatus::Running => return Err(self.busy(run_id)),
            RunStatus::Failed => {
                return Err(FlowError::NeedsResume {
                    flow: self.name().to_owned(),
                    run_id: run_id.to_owned(),
                });
            }
            RunStatus::Succeeded | RunStatus::Cancelled => return Ok(self.snapshot(&rec)),
        }
        self.drive(run_id, &token).await
    }

    /// 人工确认后从失败步骤续跑，前面已成功的步骤不重做。`actor` 写入审计历史。
    pub async fn resume(&self, run_id: &str, actor: &str) -> Result<FlowSnapshot, FlowError> {
        require_actor(actor)?;
        let rec = self.load(run_id).await?;
        if rec.state != RunStatus::Failed {
            return Err(FlowError::invalid_state(
                self.name(),
                run_id,
                rec.state,
                "resume",
            ));
        }
        let token = new_token();
        let mut data = rec.data.clone();
        data.lease = Some(self.new_lease(&token));
        data.error = None;
        if let Some(step) = data
            .steps
            .iter_mut()
            .find(|step| step.status == StepStatus::Failed)
        {
            step.status = StepStatus::Pending;
            step.budget_used = 0;
        }
        self.fire_resume(run_id, data, rec.version, actor, &token)
            .await?;
        self.drive(run_id, &token).await
    }

    /// 取消运行。无人执行时立即生效，有人执行时在当前步骤结束后停下，不打断在途的外部写入。
    pub async fn cancel(&self, run_id: &str, actor: &str) -> Result<FlowSnapshot, FlowError> {
        require_actor(actor)?;
        for _ in 0..CAS_RETRIES {
            let rec = self.load(run_id).await?;
            let mut data = rec.data.clone();
            let event = match rec.state {
                RunStatus::Cancelled => return Ok(self.snapshot(&rec)),
                RunStatus::Succeeded => {
                    return Err(FlowError::invalid_state(
                        self.name(),
                        run_id,
                        rec.state,
                        "cancel",
                    ));
                }
                RunStatus::Pending | RunStatus::Failed => FlowEvent::Cancel,
                RunStatus::Running if self.expired(&rec.data) => FlowEvent::Cancel,
                RunStatus::Running => {
                    data.cancel_requested = true;
                    FlowEvent::RequestCancel
                }
            };
            if event == FlowEvent::Cancel {
                data.lease = None;
            }
            let options = FireOptions::new()
                .with_next_data(data)
                .with_expected_version(rec.version)
                .with_actor(actor);
            match self.machine.fire(run_id, event, options).await {
                Ok(_) => return self.load_snapshot(run_id).await,
                Err(error) if is_contention(&error) => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Err(self.busy(run_id))
    }

    pub(super) async fn load(
        &self,
        run_id: &str,
    ) -> Result<TypedRecord<RunStatus, FlowData>, FlowError> {
        self.machine
            .load(run_id)
            .await?
            .ok_or_else(|| FlowError::NotFound {
                flow: self.name().to_owned(),
                run_id: run_id.to_owned(),
            })
    }

    pub(super) async fn load_snapshot(&self, run_id: &str) -> Result<FlowSnapshot, FlowError> {
        Ok(self.snapshot(&self.load(run_id).await?))
    }

    pub(super) fn snapshot(&self, rec: &TypedRecord<RunStatus, FlowData>) -> FlowSnapshot {
        FlowSnapshot {
            flow: self.name().to_owned(),
            run_id: rec.entity_id.clone(),
            status: rec.state,
            version: rec.version,
            input: rec.data.input.clone(),
            steps: rec.data.steps.clone(),
            cancel_requested: rec.data.cancel_requested,
            error: rec.data.error.clone(),
            lease_owner: rec.data.lease.as_ref().map(|lease| lease.owner.clone()),
            lease_until_unix_ms: rec.data.lease.as_ref().map(|lease| lease.until_unix_ms),
            created_at_unix_ms: rec.created_at_unix_ms,
            updated_at_unix_ms: rec.updated_at_unix_ms,
        }
    }

    pub(super) fn new_lease(&self, token: &str) -> Lease {
        let span = i64::try_from(self.def.lease.as_millis()).unwrap_or(i64::MAX);
        Lease {
            owner: token.to_owned(),
            until_unix_ms: (self.clock)().saturating_add(span),
        }
    }

    pub(super) fn expired(&self, data: &FlowData) -> bool {
        data.lease
            .as_ref()
            .is_none_or(|lease| lease.until_unix_ms <= (self.clock)())
    }

    pub(super) fn busy(&self, run_id: &str) -> FlowError {
        FlowError::Busy {
            flow: self.name().to_owned(),
            run_id: run_id.to_owned(),
        }
    }

    pub(super) fn lease_lost(&self, run_id: &str) -> FlowError {
        FlowError::LeaseLost {
            flow: self.name().to_owned(),
            run_id: run_id.to_owned(),
        }
    }

    /// 抢占执行权（创建、接管、续跑）；输给其他执行者时报 `Busy`。
    pub(super) async fn fire_claim(
        &self,
        run_id: &str,
        event: FlowEvent,
        data: FlowData,
        expected: u64,
        token: &str,
    ) -> Result<(), FlowError> {
        match self.fire(run_id, event, data, expected, None, token).await {
            Err(FlowError::LeaseLost { .. }) => Err(self.busy(run_id)),
            other => other,
        }
    }

    /// 人工续跑；另一个续跑或执行者抢先时按 `Busy` 处理。
    async fn fire_resume(
        &self,
        run_id: &str,
        data: FlowData,
        expected: u64,
        actor: &str,
        token: &str,
    ) -> Result<(), FlowError> {
        match self
            .fire(
                run_id,
                FlowEvent::Resume,
                data,
                expected,
                Some(actor),
                token,
            )
            .await
        {
            Err(FlowError::LeaseLost { .. }) => Err(self.busy(run_id)),
            other => other,
        }
    }

    /// 以持有租约的身份触发转移；版本或守卫不符说明租约已被接管，报 `LeaseLost`。
    pub(super) async fn fire_owner(
        &self,
        run_id: &str,
        event: FlowEvent,
        data: FlowData,
        expected: u64,
        actor: Option<&str>,
        token: &str,
    ) -> Result<(), FlowError> {
        match self.fire(run_id, event, data, expected, actor, token).await {
            Err(FlowError::Busy { .. }) => Err(self.lease_lost(run_id)),
            other => other,
        }
    }

    async fn fire(
        &self,
        run_id: &str,
        event: FlowEvent,
        data: FlowData,
        expected: u64,
        actor: Option<&str>,
        token: &str,
    ) -> Result<(), FlowError> {
        let mut options = FireOptions::new()
            .with_next_data(data)
            .with_expected_version(expected)
            .with_metadata(json!({ "owner": token }));
        if let Some(actor) = actor {
            options = options.with_actor(actor);
        }
        match self.machine.fire(run_id, event, options).await {
            Ok(_) => Ok(()),
            Err(error) if is_contention(&error) => Err(self.busy(run_id)),
            Err(error) => Err(error.into()),
        }
    }
}

fn require_actor(actor: &str) -> Result<(), FlowError> {
    if actor.trim().is_empty() {
        return Err(FlowError::ActorRequired);
    }
    Ok(())
}

fn new_token() -> String {
    format!("{}-{}", std::process::id(), uuid::Uuid::new_v4())
}
