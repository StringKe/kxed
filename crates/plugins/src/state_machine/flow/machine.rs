use super::model::{FlowData, FlowEvent, RunStatus};
use crate::state_machine::{GuardCtx, MachineDefinition, StateMachineError};
use std::sync::Arc;

pub(super) type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

type Ctx<'a> = GuardCtx<'a, RunStatus, FlowEvent, FlowData>;

fn holds_lease(ctx: &Ctx<'_>) -> Result<(), String> {
    let claimed = ctx.metadata.get("owner").and_then(|owner| owner.as_str());
    let holder = ctx.data.lease.as_ref().map(|lease| lease.owner.as_str());
    match (claimed, holder) {
        (Some(claimed), Some(holder)) if claimed == holder => Ok(()),
        _ => Err("caller does not hold the run lease".to_owned()),
    }
}

fn lease_expired(ctx: &Ctx<'_>, now: i64) -> Result<(), String> {
    match &ctx.data.lease {
        Some(lease) if lease.until_unix_ms > now => Err("run lease is still active".to_owned()),
        _ => Ok(()),
    }
}

fn has_actor(ctx: &Ctx<'_>) -> Result<(), String> {
    match ctx.actor {
        Some(actor) if !actor.trim().is_empty() => Ok(()),
        _ => Err("resume requires a confirming actor".to_owned()),
    }
}

/// 所有流程共用的运行状态机：持有租约的执行者才能推进，租约过期后才能被接管。
pub(super) fn machine_definition(
    flow: &str,
    clock: &Clock,
) -> Result<MachineDefinition<RunStatus, FlowEvent, FlowData>, StateMachineError> {
    use FlowEvent as E;
    use RunStatus as S;
    let expired = |clock: &Clock| {
        let clock = Arc::clone(clock);
        move |ctx: &Ctx<'_>| lease_expired(ctx, clock())
    };
    MachineDefinition::builder(format!("flow.{flow}"), S::Pending)
        .transition(S::Pending, E::Claim, S::Running)
        .transition(S::Pending, E::Cancel, S::Cancelled)
        .guarded_transition(S::Running, E::Takeover, S::Running, expired(clock))
        .guarded_transition(S::Running, E::ExpireFail, S::Failed, expired(clock))
        .guarded_transition(S::Running, E::Cancel, S::Cancelled, expired(clock))
        .guarded_transition(S::Running, E::Progress, S::Running, holds_lease)
        .guarded_transition(S::Running, E::Heartbeat, S::Running, holds_lease)
        .guarded_transition(S::Running, E::Fail, S::Failed, holds_lease)
        .guarded_transition(S::Running, E::Succeed, S::Succeeded, holds_lease)
        .guarded_transition(S::Running, E::FinishCancel, S::Cancelled, holds_lease)
        .transition(S::Running, E::RequestCancel, S::Running)
        .guarded_transition(S::Failed, E::Resume, S::Running, has_actor)
        .transition(S::Failed, E::Cancel, S::Cancelled)
        .build()
}
