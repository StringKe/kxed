use super::RuntimeViewState;
use crate::plugin::PluginDrain;

// SPEC 13.3-13.5 要求 Task barrier 先于本机 route admission 关闭，而 MailboxPlugin 在依赖图上必然排在 TaskPlugin
// 之后、逆拓扑 drain 里必然排在它之前，顺序只能由 Mailbox 在关闭路由前主动驱动一次 barrier 来满足。
pub(super) async fn run_task_barrier(ctx: &PluginDrain) {
    let Ok(view) = ctx.state::<RuntimeViewState>() else {
        return;
    };
    let Some(service) = view.runtime.plugin_state.get::<crate::TaskService>() else {
        return;
    };
    // barrier 超时由随后的 TaskPlugin::drain 汇报，这里重复上报只会让退出错误翻倍。
    let _ = service.drain_for(ctx.remaining()).await;
}
