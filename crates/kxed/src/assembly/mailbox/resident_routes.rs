//! kind 26/27/28（`KIND_RESIDENT_CALL` / `_NOTIFY` / `_RELEASE`）的 owner 侧路由；`ResidentPlugin` 无 `#[resident]` 声明时不 `provide` `ResidentService`，这里直接空转，不注册任何 route。

use super::{MailboxRouter, RuntimeViewState};
use crate::plugin::{PluginId, PluginResult};
use kxed_runtime::fabric::{KIND_RESIDENT_CALL, KIND_RESIDENT_NOTIFY, KIND_RESIDENT_RELEASE};
use kxed_runtime::resident::{ResidentPlugin, ResidentService};
use std::sync::Arc;
use tracing::Instrument as _;

pub(super) fn register_resident_routes(
    router: &mut MailboxRouter,
    view: &RuntimeViewState,
) -> PluginResult {
    let Some(service) = view.runtime.plugin_state.get::<ResidentService>() else {
        return Ok(());
    };
    let owner = PluginId::of::<ResidentPlugin>();
    register_call(router, owner, &service)?;
    register_notify(router, owner, &service)?;
    register_release(router, owner, &service)
}

fn register_call(
    router: &mut MailboxRouter,
    owner: PluginId,
    service: &Arc<ResidentService>,
) -> PluginResult {
    let service = service.clone();
    router.register_ask(KIND_RESIDENT_CALL, owner, move |envelope| {
        let service = service.clone();
        let span = handle_span(envelope.trace.as_ref());
        Box::pin(
            async move { Ok(kxed_runtime::resident::dispatch_call(service, envelope.payload).await) }
                .instrument(span),
        )
    })
}

/// 调用方的 trace 上下文随 envelope 到达；入站 span 在这里建立，actor 执行 handler 时沿用它。
fn handle_span(trace: Option<&[u8; kxed_core::trace::TRACE_CONTEXT_LEN]>) -> tracing::Span {
    trace
        .map(kxed_core::TraceContext::from_bytes)
        .and_then(|parent| kxed_core::trace::instrument(&parent, "resident.handle"))
        .unwrap_or_else(tracing::Span::none)
}

fn register_notify(
    router: &mut MailboxRouter,
    owner: PluginId,
    service: &Arc<ResidentService>,
) -> PluginResult {
    let service = service.clone();
    router.register_tell(KIND_RESIDENT_NOTIFY, owner, move |envelope| {
        handle_span(envelope.trace.as_ref())
            .in_scope(|| kxed_runtime::resident::dispatch_notify(service.clone(), envelope.payload))
    })
}

fn register_release(
    router: &mut MailboxRouter,
    owner: PluginId,
    service: &Arc<ResidentService>,
) -> PluginResult {
    let service = service.clone();
    router.register_ask(KIND_RESIDENT_RELEASE, owner, move |envelope| {
        let service = service.clone();
        Box::pin(async move {
            let reply = kxed_runtime::resident::dispatch_release(
                service,
                envelope.source,
                envelope.payload,
            );
            Ok(reply.await)
        })
    })
}
