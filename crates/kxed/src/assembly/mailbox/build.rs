use super::{MailboxRouter, RuntimeViewState};
use crate::plugin::PluginResult;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use super::resident_routes::register_resident_routes;
use super::routes::{
    register_dispatch_routes, register_event_routes, register_presence_routes, register_task_routes,
};

pub(crate) fn build_mailbox_router(view: &RuntimeViewState) -> PluginResult<Arc<MailboxRouter>> {
    let mailbox = super::routes::build_app_mailbox(view);
    let mut router = MailboxRouter {
        open: AtomicBool::new(true),
        task_eligible: view
            .runtime
            .capabilities
            .contains(kxed_core::ProcessCapabilities::TASK_EXECUTION),
        remote_task_rejects: view.runtime.remote_task_rejects.clone(),
        tell: HashMap::new(),
        ask: HashMap::new(),
        tell_parts: HashMap::new(),
        ask_parts: HashMap::new(),
    };
    register_presence_routes(&mut router, &mailbox)?;
    register_event_routes(&mut router, &mailbox)?;
    register_dispatch_routes(&mut router, &mailbox)?;
    register_task_routes(&mut router, view)?;
    register_resident_routes(&mut router, view)?;
    register_livewire_routes(&mut router, view)?;
    Ok(Arc::new(router))
}

/// kind 29 只在 LivewirePlugin 以 forward 开启启动时注册；N=1 没有 inbound，
/// 这张 parts 表保持为空，集群内不会出现指向它的路由。ask 与 tell 各注册
/// 一次：ask 服务 owner 侧的转发请求，tell 服务 keepalive 与推送泵回推帧。
fn register_livewire_routes(router: &mut MailboxRouter, view: &RuntimeViewState) -> PluginResult {
    #[cfg(feature = "livewire")]
    {
        let Some(inbound) = view
            .runtime
            .plugin_state
            .get::<crate::plugins::livewire::LivewireInbound>()
        else {
            return Ok(());
        };
        let Some(forward) = view
            .runtime
            .plugin_state
            .get::<crate::plugins::livewire::LivewireForward>()
        else {
            return Ok(());
        };
        router.register_ask_parts(
            kxed_fabric::KIND_LIVEWIRE,
            crate::plugins::livewire::LivewireInbound::owner_id(),
            move |parts| inbound.clone().on_ask_parts(parts),
        )?;
        router.register_tell_parts(
            kxed_fabric::KIND_LIVEWIRE,
            crate::plugins::livewire::LivewireInbound::owner_id(),
            move |parts| forward.clone().on_socket_tell(parts),
        )
    }
    #[cfg(not(feature = "livewire"))]
    {
        let _ = (router, view);
        Ok(())
    }
}
