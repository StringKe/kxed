#[cfg(feature = "domain-events-mesh")]
use crate::domain_events::MESH_TOPIC_EVENT;
use crate::domain_events::error::DomainEventError;
use crate::domain_events::types::DomainEventEnvelope;
#[cfg(feature = "domain-events-mesh")]
use crate::domain_events::types::DomainEventRoute;
#[cfg(feature = "domain-events-mesh")]
use crate::mesh::{AppCtxMesh, MeshClient};
use futures_util::future::BoxFuture;
use futures_util::stream::{self, StreamExt as _};
#[cfg(feature = "domain-events-mesh")]
use kxed_core::AppCtx;
#[cfg(feature = "domain-events-mesh")]
use std::collections::BTreeMap;
use std::sync::Arc;

const DEFAULT_FANOUT_CONCURRENCY: usize = 8;

/// Outbox Relay 的底层投递通道抽象。
pub trait DomainEventTransport: Send + Sync {
    fn deliver<'a>(
        &'a self,
        envelope: &'a DomainEventEnvelope,
    ) -> BoxFuture<'a, Result<(), DomainEventError>>;
}

/// 可选的外部 Webhook 桥接回调，可直接对接 `kxed::plugins::webhook::SignedWebhookOutbox` 等外部投递设施。
pub trait WebhookBridge: Send + Sync {
    fn on_deliver<'a>(
        &'a self,
        envelope: &'a DomainEventEnvelope,
    ) -> BoxFuture<'a, Result<(), DomainEventError>>;
}

impl<F, Fut> WebhookBridge for F
where
    F: Fn(&DomainEventEnvelope) -> Fut + Send + Sync,
    Fut: std::future::Future<Output = Result<(), DomainEventError>> + Send + 'static,
{
    fn on_deliver<'a>(
        &'a self,
        envelope: &'a DomainEventEnvelope,
    ) -> BoxFuture<'a, Result<(), DomainEventError>> {
        Box::pin((self)(envelope))
    }
}

/// 空投递通道（仅本地消费或未配置远端路由时使用）。
#[derive(Default)]
pub struct NoopTransport;

impl DomainEventTransport for NoopTransport {
    fn deliver<'a>(
        &'a self,
        _envelope: &'a DomainEventEnvelope,
    ) -> BoxFuture<'a, Result<(), DomainEventError>> {
        Box::pin(async { Ok(()) })
    }
}

/// 在主投递通道成功后有界并发执行外部 Webhook 桥接回调的组合通道。
pub struct BridgedTransport {
    inner: Arc<dyn DomainEventTransport>,
    bridges: Vec<Arc<dyn WebhookBridge>>,
}

impl BridgedTransport {
    pub fn new(inner: Arc<dyn DomainEventTransport>, bridges: Vec<Arc<dyn WebhookBridge>>) -> Self {
        Self { inner, bridges }
    }
}

impl DomainEventTransport for BridgedTransport {
    fn deliver<'a>(
        &'a self,
        envelope: &'a DomainEventEnvelope,
    ) -> BoxFuture<'a, Result<(), DomainEventError>> {
        Box::pin(async move {
            self.inner.deliver(envelope).await?;
            match self.bridges.as_slice() {
                [] => Ok(()),
                [single] => single.on_deliver(envelope).await,
                many => {
                    let futs: Vec<_> = many
                        .iter()
                        .map(|bridge| bridge.on_deliver(envelope))
                        .collect();
                    let mut stream =
                        stream::iter(futs).buffer_unordered(DEFAULT_FANOUT_CONCURRENCY);
                    while let Some(res) = stream.next().await {
                        res?;
                    }
                    Ok(())
                }
            }
        })
    }
}

/// 根据路由表筛选目标消费组与 Mesh peer；通配路由 `"*"` 与事件名命中的路由一起生效。
#[cfg(feature = "domain-events-mesh")]
pub(crate) fn match_routes(
    routes: &BTreeMap<String, Vec<DomainEventRoute>>,
    event_name: &str,
    target_consumer_group: Option<&str>,
) -> Vec<DomainEventRoute> {
    let mut matched = Vec::new();
    if let Some(specific) = routes.get(event_name) {
        matched.extend(specific.iter().cloned());
    }
    if let Some(wildcard) = routes.get("*") {
        matched.extend(wildcard.iter().cloned());
    }
    if let Some(group) = target_consumer_group {
        matched.retain(|route| route.consumer_group == group);
    }
    matched
}

/// 基于 `MeshPlugin` 的跨服务领域事件投递通道，走 `notify_ack("_kxed.domain_event.v1")` 扇出。
#[cfg(feature = "domain-events-mesh")]
#[derive(Clone)]
pub struct MeshDomainEventTransport {
    mesh: MeshClient,
    routes: Arc<BTreeMap<String, Vec<DomainEventRoute>>>,
}

#[cfg(feature = "domain-events-mesh")]
impl MeshDomainEventTransport {
    pub fn new(mesh: MeshClient, routes: BTreeMap<String, Vec<DomainEventRoute>>) -> Self {
        Self {
            mesh,
            routes: Arc::new(routes),
        }
    }

    pub fn from_app_ctx(ctx: &AppCtx, routes: BTreeMap<String, Vec<DomainEventRoute>>) -> Self {
        Self::new(ctx.mesh(), routes)
    }

    pub fn mesh(&self) -> &MeshClient {
        &self.mesh
    }
}

#[cfg(feature = "domain-events-mesh")]
impl DomainEventTransport for MeshDomainEventTransport {
    fn deliver<'a>(
        &'a self,
        envelope: &'a DomainEventEnvelope,
    ) -> BoxFuture<'a, Result<(), DomainEventError>> {
        Box::pin(async move {
            let targets = match_routes(
                &self.routes,
                &envelope.event_name,
                envelope.target_consumer_group.as_deref(),
            );
            if targets.is_empty() {
                if let Some(target) = &envelope.target_consumer_group {
                    return Err(DomainEventError::ConsumerGroupNotFound {
                        event_name: envelope.event_name.clone(),
                        consumer_group: target.clone(),
                    });
                }
                return Ok(());
            }
            let traceparent = kxed_core::trace::current()
                .map(kxed_core::TraceContext::to_traceparent)
                .or_else(|| envelope.traceparent.clone());
            let mut stream = stream::iter(targets)
                .map(|route| {
                    let traceparent = traceparent.clone();
                    async move {
                        let mut outbound = envelope.clone();
                        outbound.target_consumer_group = Some(route.consumer_group.clone());
                        let mut peer = self.mesh.peer(&route.target_peer);
                        if let Some(request_id) = &envelope.request_id {
                            peer = peer.with_meta("x-request-id", request_id.clone());
                        }
                        if let Some(tp) = traceparent {
                            peer = peer.with_meta("traceparent", tp);
                        }
                        peer.notify_ack(MESH_TOPIC_EVENT, &outbound)
                            .await
                            .map_err(|err| {
                                DomainEventError::Transport(format!(
                                    "mesh notify_ack to peer `{}` (group `{}`) failed: {err}",
                                    route.target_peer, route.consumer_group
                                ))
                            })
                    }
                })
                .buffer_unordered(DEFAULT_FANOUT_CONCURRENCY);
            while let Some(res) = stream.next().await {
                res?;
            }
            Ok(())
        })
    }
}

#[cfg(feature = "domain-events-mesh")]
pub(crate) fn install_mesh_handlers(
    ctx: &kxed_core::plugin::PluginRun,
    service: &crate::domain_events::DomainEvents,
) {
    use crate::domain_events::MESH_RPC_REPLAY;
    use crate::domain_events::types::ReplayRequest;
    use crate::mesh::plugin::MeshHandlerRegistrar;
    use kxed_core::AppErr;

    let Some(registrar) = ctx.app_state().get::<MeshHandlerRegistrar>() else {
        return;
    };
    let inbound_svc = service.clone();
    registrar.register_notify(
        MESH_TOPIC_EVENT,
        move |_caller, envelope: DomainEventEnvelope| {
            let svc = inbound_svc.clone();
            async move {
                let receipts = svc
                    .dispatch_inbound_with_receipts(envelope)
                    .await
                    .map_err(AppErr::from)?;
                for receipt in receipts {
                    if let Some(reason) = receipt.skip_reason {
                        tracing::debug!(
                            consumer_group = %receipt.consumer_group,
                            mode = receipt.mode.as_str(),
                            outcome = receipt.outcome.as_str(),
                            reason = reason.as_str(),
                            entity_key = receipt.entity_key.as_deref().unwrap_or(""),
                            "mesh inbound domain event skipped"
                        );
                    }
                }
                Ok(())
            }
        },
    );
    let replay_svc = service.clone();
    registrar.register_call(MESH_RPC_REPLAY, move |_caller, request: ReplayRequest| {
        let svc = replay_svc.clone();
        async move { svc.replay(request).await.map_err(AppErr::from) }
    });
}
