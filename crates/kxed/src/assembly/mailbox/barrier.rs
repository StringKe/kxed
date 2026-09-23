use super::RuntimeViewState;
use crate::plugin::{PluginDrain, PluginResult};
use std::time::Duration;

/// barrier 之后还有 RuntimeView、Task、Resident 三个节点要 drain，全额吃掉预算会让实体 actor 的
/// deactivate 与 resident-placement-watch 直接被 abort 而不是收口。按总窗口的四分之一预留，
/// 三个节点各拿一份还剩一份给实体 deactivate；floor 保住 1s 下界，短窗口下不至于一点都不留。
const RESIDUAL_DRAIN_FRACTION: f32 = 0.25;
const RESIDUAL_DRAIN_FLOOR: Duration = Duration::from_secs(1);

// SPEC 13.3-13.5 要求 Task barrier 先于本机 route admission 关闭，而 MailboxPlugin 在依赖图上必然排在 TaskPlugin
// 之后、逆拓扑 drain 里必然排在它之前，顺序只能由 Mailbox 在关闭路由前主动驱动一次 barrier 来满足。
pub(super) async fn run_task_barrier(ctx: &PluginDrain) -> PluginResult {
    let Ok(view) = ctx.state::<RuntimeViewState>() else {
        return Ok(());
    };
    let Some(service) = view.runtime.plugin_state.get::<crate::TaskService>() else {
        return Ok(());
    };
    let residual = ctx.slice(RESIDUAL_DRAIN_FRACTION, RESIDUAL_DRAIN_FLOOR);
    let drain = service
        .drain_for(ctx.remaining().saturating_sub(residual))
        .await;
    // custom plugin 的 managed service 会在后续 drain 中停止，Task 必须先完成取消与 join。
    let shutdown = service
        .shutdown_for(ctx.remaining().saturating_sub(residual / 2))
        .await;
    match (drain, shutdown) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) => Err(format!("Task drain failed: {error}").into()),
        (Ok(()), Err(error)) => Err(format!("Task cleanup failed: {error}").into()),
        (Err(drain), Err(shutdown)) => {
            Err(format!("Task drain failed: {drain}; cleanup failed: {shutdown}").into())
        }
    }
}
