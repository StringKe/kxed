use super::definition::{StepCtx, StepDef, StepDone, StepFailure, StepKind};
use super::error::FlowError;
use super::model::{FlowData, FlowEvent, FlowSnapshot, RunStatus, StepStatus};
use super::runner::{CAS_RETRIES, Flow};
use crate::state_machine::TypedRecord;
use crate::state_machine::store::now_unix_ms;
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
            let current_effect = def.effective_effect();
            let can_auto_retry = step.effect.can_auto_retry() && current_effect.can_auto_retry();
            if can_auto_retry && step.budget_used < def.max_attempts {
                step.effect = current_effect;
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
        loop {
            let rec = self.load(run_id).await?;
            if !owns(&rec.data, token) {
                return Err(self.lease_lost(run_id));
            }
            if rec.data.cancel_requested {
                self.commit_owner(run_id, FlowEvent::FinishCancel, token, |data| {
                    data.lease = None;
                    data.cancel_requested = false;
                })
                .await?;
                return self.load_snapshot(run_id).await;
            }
            let Some(index) = rec
                .data
                .steps
                .iter()
                .position(|step| step.status != StepStatus::Succeeded)
            else {
                self.commit_owner(run_id, FlowEvent::Succeed, token, |data| {
                    data.lease = None;
                })
                .await?;
                return self.load_snapshot(run_id).await;
            };
            let step = &rec.data.steps[index];
            if step.status != StepStatus::Pending {
                let message = format!("step `{}` is `{:?}` while driving", step.step, step.status);
                self.commit_owner(run_id, FlowEvent::Fail, token, |data| {
                    data.error = Some(message.clone());
                    data.lease = None;
                })
                .await?;
                return self.load_snapshot(run_id).await;
            }
            let def = self
                .def
                .find(&step.step)
                .ok_or_else(|| FlowError::UnknownStep {
                    step: step.step.clone(),
                })?;
            let current_effect = def.effective_effect();
            let Some(mut ctx) = self.step_ctx(&rec, index) else {
                return Err(self.lease_lost(run_id));
            };
            let attempt = rec.data.steps[index].attempts.saturating_add(1);
            ctx.attempt = attempt;
            let started = now_unix_ms();
            self.commit_owner(run_id, FlowEvent::Progress, token, |data| {
                let record = &mut data.steps[index];
                record.effect = current_effect;
                record.status = StepStatus::Running;
                record.attempts += 1;
                record.started_at_unix_ms = Some(started);
                record.finished_at_unix_ms = None;
                data.lease = Some(self.new_lease(token));
            })
            .await?;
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
                            let finished = now_unix_ms();
                            self.commit_owner(run_id, FlowEvent::Fail, token, |data| {
                                let record = &mut data.steps[index];
                                record.attempts = attempt;
                                record.status = StepStatus::Failed;
                                record.error = Some(message.clone());
                                record.finished_at_unix_ms = Some(finished);
                                data.error = Some(message.clone());
                                data.lease = None;
                            })
                            .await?;
                            return self.load_snapshot(run_id).await;
                        }
                        Err(error) => return Err(error),
                    };
                    let finished = now_unix_ms();
                    self.commit_owner(run_id, FlowEvent::Progress, token, |data| {
                        let record = &mut data.steps[index];
                        record.status = StepStatus::Succeeded;
                        record.attempts = attempt;
                        record.input = done.input.clone();
                        record.output = done.output.clone();
                        record.error = None;
                        record.finished_at_unix_ms = Some(finished);
                        data.steps.splice(index + 1..index + 1, children.clone());
                        data.lease = Some(self.new_lease(token));
                    })
                    .await?;
                }
                Err(failure) => {
                    let can_retry = current_effect.can_auto_retry()
                        && rec.data.steps[index].budget_used.saturating_add(1) < def.max_attempts;
                    if can_retry {
                        self.commit_owner(run_id, FlowEvent::Progress, token, |data| {
                            let record = &mut data.steps[index];
                            record.attempts = attempt;
                            record.error = Some(failure.message.clone());
                            record.budget_used += 1;
                            record.status = StepStatus::Pending;
                            data.lease = Some(self.new_lease(token));
                        })
                        .await?;
                        if self
                            .run_with_heartbeat(
                                run_id,
                                token,
                                tokio::time::sleep(self.def.retry_delay),
                            )
                            .await?
                            .is_none()
                        {
                            return Err(self.lease_lost(run_id));
                        }
                    } else {
                        let finished = started.max(now_unix_ms());
                        self.commit_owner(run_id, FlowEvent::Fail, token, |data| {
                            let record = &mut data.steps[index];
                            record.attempts = attempt;
                            record.error = Some(failure.message.clone());
                            record.status = StepStatus::Failed;
                            record.finished_at_unix_ms = Some(finished);
                            data.error = Some(failure.message.clone());
                            data.lease = None;
                        })
                        .await?;
                        return self.load_snapshot(run_id).await;
                    }
                }
            }
        }
    }

    /// 以持有租约的身份提交状态变更；若仅因并发 `RequestCancel` 触发版本冲突则重读重试，
    /// 真正失去租约时返回 `LeaseLost`。
    async fn commit_owner(
        &self,
        run_id: &str,
        event: FlowEvent,
        token: &str,
        mutate: impl Fn(&mut FlowData),
    ) -> Result<(), FlowError> {
        for _ in 0..CAS_RETRIES {
            let rec = self.load(run_id).await?;
            if !owns(&rec.data, token) || rec.state != RunStatus::Running {
                return Err(self.lease_lost(run_id));
            }
            let mut data = rec.data.clone();
            mutate(&mut data);
            match self
                .fire_owner(run_id, event, data, rec.version, None, token)
                .await
            {
                Ok(()) => return Ok(()),
                Err(FlowError::LeaseLost { .. }) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(self.lease_lost(run_id))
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
        self.run_with_heartbeat(run_id, token, work).await
    }

    /// 运行异步等待或步骤执行，每隔三分之一租期续租一次；失去租约时返回 `None`。
    async fn run_with_heartbeat<T, F>(
        &self,
        run_id: &str,
        token: &str,
        work: F,
    ) -> Result<Option<T>, FlowError>
    where
        F: std::future::Future<Output = T>,
    {
        let interval = (self.def.lease / 3).max(Duration::from_millis(1));
        tokio::pin!(work);
        let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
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
        match self
            .commit_owner(run_id, FlowEvent::Heartbeat, token, |data| {
                data.lease = Some(self.new_lease(token));
            })
            .await
        {
            Ok(()) => Ok(true),
            Err(FlowError::LeaseLost { .. }) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

fn owns(data: &FlowData, token: &str) -> bool {
    data.lease
        .as_ref()
        .is_some_and(|lease| lease.owner == token)
}
