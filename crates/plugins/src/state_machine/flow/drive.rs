use super::definition::{StepCtx, StepDef, StepDone, StepFailure, StepKind};
use super::error::FlowError;
use super::model::{FlowData, FlowEvent, FlowSnapshot, RunStatus, StepStatus};
use super::runner::{is_contention, Flow, CAS_RETRIES};
use crate::state_machine::store::now_unix_ms;
use crate::state_machine::TypedRecord;
use serde_json::json;
use std::time::Duration;

impl Flow {
    /// 接管过期租约。上一个执行者停在执行中的步骤按副作用类型处理：可自动重试的回待做，
    /// 否则无法确认外部写入是否已生效，直接标为失败等待人工确认。
    pub(super) async fn takeover(
        &self,
        rec: &TypedRecord<RunStatus, FlowData>,
        token: &str,
    ) -> Result<Option<FlowSnapshot>, FlowError> {
        let run_id = rec.entity_id.as_str();
        let mut data = rec.data.clone();
        data.lease = Some(self.new_lease(token));
        let mut event = FlowEvent::Takeover;
        if let Some(step) = data
            .steps
            .iter_mut()
            .find(|step| step.status == StepStatus::Running)
        {
            let def = self
                .def
                .find(&step.step)
                .ok_or_else(|| FlowError::UnknownStep {
                    step: step.step.clone(),
                })?;
            if step.effect.can_auto_retry() && step.budget_used < def.max_attempts {
                step.status = StepStatus::Pending;
            } else {
                step.status = StepStatus::Failed;
                step.error =
                    Some("executor lost while the step was running; outcome unknown".to_owned());
                step.finished_at_unix_ms = Some(now_unix_ms());
                data.lease = None;
                data.error = step.error.clone();
                event = FlowEvent::ExpireFail;
            }
        }
        self.fire_claim(run_id, event, data, rec.version, token)
            .await?;
        if event == FlowEvent::ExpireFail {
            return Ok(Some(self.load_snapshot(run_id).await?));
        }
        Ok(None)
    }

    pub(super) async fn drive(&self, run_id: &str, token: &str) -> Result<FlowSnapshot, FlowError> {
        let mut retries = 0usize;
        loop {
            let rec = self.load(run_id).await?;
            if !owns(&rec.data, token) {
                return Err(self.lease_lost(run_id));
            }
            if rec.data.cancel_requested {
                let mut data = rec.data.clone();
                data.lease = None;
                data.cancel_requested = false;
                self.fire_owner(
                    run_id,
                    FlowEvent::FinishCancel,
                    data,
                    rec.version,
                    None,
                    token,
                )
                .await?;
                return self.load_snapshot(run_id).await;
            }
            let Some(index) = rec
                .data
                .steps
                .iter()
                .position(|step| step.status != StepStatus::Succeeded)
            else {
                let mut data = rec.data.clone();
                data.lease = None;
                self.fire_owner(run_id, FlowEvent::Succeed, data, rec.version, None, token)
                    .await?;
                return self.load_snapshot(run_id).await;
            };
            let step = &rec.data.steps[index];
            if step.status != StepStatus::Pending {
                let mut data = rec.data.clone();
                data.error = Some(format!(
                    "step `{}` is `{:?}` while driving",
                    step.step, step.status
                ));
                data.lease = None;
                self.fire_owner(run_id, FlowEvent::Fail, data, rec.version, None, token)
                    .await?;
                return self.load_snapshot(run_id).await;
            }
            let def = self
                .def
                .find(&step.step)
                .ok_or_else(|| FlowError::UnknownStep {
                    step: step.step.clone(),
                })?;
            let Some(ctx) = self.step_ctx(&rec, index) else {
                return Err(self.lease_lost(run_id));
            };
            let attempt = rec.data.steps[index].attempts.saturating_add(1);
            let mut ctx = ctx;
            ctx.attempt = attempt;
            match self.begin_step(run_id, index, token).await {
                Ok(true) => {}
                Ok(false) => return Err(self.lease_lost(run_id)),
                Err(error) if is_contention(&error) && retries < CAS_RETRIES => {
                    retries += 1;
                    continue;
                }
                Err(error) => return Err(error.into()),
            }
            retries = 0;
            let started = now_unix_ms();
            let outcome = self.execute(def, ctx, run_id, token).await?;
            let Some(outcome) = outcome else {
                return Err(self.lease_lost(run_id));
            };
            let rec = self.load(run_id).await?;
            if !owns(&rec.data, token) {
                return Err(self.lease_lost(run_id));
            }
            match outcome {
                Ok(done) => {
                    let children = match self.expand(def, &rec, index, &done) {
                        Ok(children) => children,
                        Err(FlowError::InvalidDefinition(message)) => {
                            let mut data = rec.data.clone();
                            let record = &mut data.steps[index];
                            record.attempts = attempt;
                            record.status = StepStatus::Failed;
                            record.error = Some(message.clone());
                            record.finished_at_unix_ms = Some(now_unix_ms());
                            data.error = Some(message);
                            data.lease = None;
                            self.fire_owner(
                                run_id,
                                FlowEvent::Fail,
                                data,
                                rec.version,
                                None,
                                token,
                            )
                            .await?;
                            return self.load_snapshot(run_id).await;
                        }
                        Err(error) => return Err(error),
                    };
                    let mut data = rec.data.clone();
                    let record = &mut data.steps[index];
                    record.status = StepStatus::Succeeded;
                    record.attempts = attempt;
                    record.input = done.input;
                    record.output = done.output;
                    record.error = None;
                    record.finished_at_unix_ms = Some(now_unix_ms());
                    data.steps.splice(index + 1..index + 1, children);
                    self.fire_owner(run_id, FlowEvent::Progress, data, rec.version, None, token)
                        .await?;
                }
                Err(failure) => {
                    let can_retry = def.effect.can_auto_retry()
                        && rec.data.steps[index].budget_used.saturating_add(1) < def.max_attempts;
                    let mut data = rec.data.clone();
                    let record = &mut data.steps[index];
                    record.attempts = attempt;
                    record.error = Some(failure.message.clone());
                    if can_retry {
                        record.budget_used += 1;
                        record.status = StepStatus::Pending;
                        self.fire_owner(
                            run_id,
                            FlowEvent::Progress,
                            data,
                            rec.version,
                            None,
                            token,
                        )
                        .await?;
                        tokio::time::sleep(self.def.retry_delay).await;
                    } else {
                        record.status = StepStatus::Failed;
                        record.finished_at_unix_ms = Some(started.max(now_unix_ms()));
                        data.error = Some(failure.message);
                        data.lease = None;
                        self.fire_owner(run_id, FlowEvent::Fail, data, rec.version, None, token)
                            .await?;
                        return self.load_snapshot(run_id).await;
                    }
                }
            }
        }
    }

    /// 把步骤标为执行中并计入一次尝试；租约已被接管时返回 `false`。
    async fn begin_step(
        &self,
        run_id: &str,
        index: usize,
        token: &str,
    ) -> Result<bool, crate::state_machine::StateMachineError> {
        for _ in 0..CAS_RETRIES {
            let rec = self.machine.load(run_id).await?.ok_or_else(|| {
                crate::state_machine::StateMachineError::NotFound {
                    machine: format!("flow.{}", self.name()),
                    entity_id: run_id.to_owned(),
                }
            })?;
            if !owns(&rec.data, token) || rec.state != RunStatus::Running {
                return Ok(false);
            }
            let mut data = rec.data.clone();
            let record = &mut data.steps[index];
            record.status = StepStatus::Running;
            record.attempts += 1;
            record.started_at_unix_ms = Some(now_unix_ms());
            record.finished_at_unix_ms = None;
            let options = crate::state_machine::FireOptions::new()
                .with_next_data(data)
                .with_expected_version(rec.version)
                .with_metadata(json!({ "owner": token }));
            match self
                .machine
                .fire(run_id, FlowEvent::Progress, options)
                .await
            {
                Ok(_) => return Ok(true),
                Err(error) if is_contention(&error) => continue,
                Err(error) => return Err(error),
            }
        }
        Ok(false)
    }

    /// 执行步骤并在运行期间续租；返回 `None` 表示租约被接管，已停止。
    async fn execute(
        &self,
        def: &StepDef,
        ctx: StepCtx,
        run_id: &str,
        token: &str,
    ) -> Result<Option<Result<StepDone, StepFailure>>, FlowError> {
        let work = match &def.kind {
            StepKind::Plain(handler) => handler(ctx),
            StepKind::FanOut { discover, .. } => {
                let discover = std::sync::Arc::clone(discover);
                Box::pin(async move {
                    let targets = discover(ctx).await?;
                    Ok(StepDone::new(json!({ "targets": targets })))
                })
            }
        };
        let interval = (self.def.lease / 3).max(Duration::from_millis(1));
        tokio::pin!(work);
        let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                result = &mut work => return Ok(Some(result)),
                _ = ticker.tick() => {
                    if !self.renew(run_id, token).await? {
                        return Ok(None);
                    }
                }
            }
        }
    }

    async fn renew(&self, run_id: &str, token: &str) -> Result<bool, FlowError> {
        let rec = self.load(run_id).await?;
        if !owns(&rec.data, token) || rec.state != RunStatus::Running {
            return Ok(false);
        }
        let mut data = rec.data.clone();
        data.lease = Some(self.new_lease(token));
        match self
            .fire_owner(run_id, FlowEvent::Heartbeat, data, rec.version, None, token)
            .await
        {
            Ok(()) => Ok(true),
            Err(FlowError::LeaseLost { .. }) | Err(FlowError::Busy { .. }) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

fn owns(data: &FlowData, token: &str) -> bool {
    data.lease
        .as_ref()
        .is_some_and(|lease| lease.owner == token)
}
