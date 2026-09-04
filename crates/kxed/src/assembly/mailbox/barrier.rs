use super::RuntimeViewState;
use crate::plugin::PluginDrain;
use std::time::Duration;

/// barrier 之后还有 RuntimeView、Task、Resident 三个节点要 drain，全额吃掉预算会让实体 actor 的
/// deactivate 与 resident-placement-watch 直接被 abort 而不是收口。按总窗口的四分之一预留，
/// 三个节点各拿一份还剩一份给实体 deactivate；floor 保住 1s 下界，短窗口下不至于一点都不留。
const RESIDUAL_DRAIN_FRACTION: f32 = 0.25;
const RESIDUAL_DRAIN_FLOOR: Duration = Duration::from_secs(1);

// SPEC 13.3-13.5 要求 Task barrier 先于本机 route admission 关闭，而 MailboxPlugin 在依赖图上必然排在 TaskPlugin
// 之后、逆拓扑 drain 里必然排在它之前，顺序只能由 Mailbox 在关闭路由前主动驱动一次 barrier 来满足。
pub(super) async fn run_task_barrier(ctx: &PluginDrain) {
    let Ok(view) = ctx.state::<RuntimeViewState>() else {
        return;
    };
    let Some(service) = view.runtime.plugin_state.get::<crate::TaskService>() else {
        return;
    };
    let residual = ctx.slice(RESIDUAL_DRAIN_FRACTION, RESIDUAL_DRAIN_FLOOR);
    // barrier 超时由随后的 TaskPlugin::drain 汇报，这里重复上报只会让退出错误翻倍。
    let _ = service
        .drain_for(ctx.remaining().saturating_sub(residual))
        .await;
}
