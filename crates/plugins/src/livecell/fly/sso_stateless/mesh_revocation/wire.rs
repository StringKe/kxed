use super::{
    MeshRevocationHook, SpokeRevocationCache, SsoCheckRevocationRequest,
    SsoCheckRevocationResponse, SsoEndSessionRequest, SsoEndSessionResponse, SsoRevokedEvent,
    MESH_METHOD_SSO_CHECK_REVOCATION, MESH_METHOD_SSO_END_SESSION, MESH_TOPIC_SSO_REVOKED,
};
use crate::livecell::fly::sso_revocation::FlySsoRevocationConfig;
use crate::livecell::fly::sso_stateless::hub_logout::HubSessionEnder;
use crate::livecell::fly::sso_stateless::StatelessSsoRuntime;
use crate::mesh::client::{MeshClient, MeshRuntime};
use crate::mesh::plugin::MeshHandlerRegistrar;
use kxed_core::{AppCtx, AppErr};
use std::collections::BTreeSet;
use std::sync::{Arc, Weak};

#[derive(Clone)]
pub(crate) struct HubRevocationBroadcaster {
    runtime: Arc<MeshRuntime>,
    app_ctx: AppCtx,
}

impl HubRevocationBroadcaster {
    pub(crate) fn new(runtime: Arc<MeshRuntime>, app_ctx: AppCtx) -> Self {
        Self { runtime, app_ctx }
    }

    pub(crate) fn broadcast(&self, event: SsoRevokedEvent) {
        let client = MeshClient::new(Some(Arc::clone(&self.runtime)), &self.app_ctx);
        let peers = client.peers();
        if peers.is_empty() {
            return;
        }
        tokio::spawn(async move {
            let mut targets = BTreeSet::new();
            for peer in peers {
                if !peer.draining {
                    targets.insert((peer.slug, peer.instance_id));
                }
            }
            for (slug, instance_id) in targets {
                if let Err(error) = client
                    .peer(&slug)
                    .instance(&instance_id)
                    .notify(MESH_TOPIC_SSO_REVOKED, &event)
                    .await
                {
                    tracing::debug!(
                        target: "kxed::livecell::sso",
                        peer = %slug,
                        instance = %instance_id,
                        %error,
                        "SSO revocation push notification to peer failed (Pull TTL will cover)"
                    );
                }
            }
        });
    }
}

pub(crate) fn register_hub_rpc(
    registrar: &MeshHandlerRegistrar,
    runtime: Weak<StatelessSsoRuntime>,
) {
    let runtime_for_logout = runtime.clone();
    registrar.register_call(
        MESH_METHOD_SSO_CHECK_REVOCATION,
        move |_caller, req: SsoCheckRevocationRequest| {
            let runtime = runtime.clone();
            async move {
                let Some(rt) = runtime.upgrade() else {
                    return Err(AppErr::internal("stateless SSO runtime unavailable"));
                };
                let claims = req.into_claims();
                let revoked = rt.is_revoked_or_inactive(&claims).await;
                Ok(SsoCheckRevocationResponse { revoked })
            }
        },
    );
    registrar.register_call(
        MESH_METHOD_SSO_END_SESSION,
        move |_caller, req: SsoEndSessionRequest| {
            let runtime = runtime_for_logout.clone();
            async move {
                let Some(rt) = runtime.upgrade() else {
                    return Err(AppErr::internal("stateless SSO runtime unavailable"));
                };
                let ended = rt.end_session_from_ticket(&req.ticket).await?;
                Ok(SsoEndSessionResponse { ended })
            }
        },
    );
}

/// Spoke 退出时请 Hub 结束票据所属会话；票据由 Hub 验签，Mesh peer 不能凭裸用户 ID 让别人下线。
pub(crate) fn build_spoke_session_ender(
    mesh_runtime: Arc<MeshRuntime>,
    app_ctx: AppCtx,
    hub_peer: String,
    config: &FlySsoRevocationConfig,
) -> HubSessionEnder {
    let timeout = config.timeout();
    HubSessionEnder(Arc::new(move |ticket| {
        let client = MeshClient::new(Some(Arc::clone(&mesh_runtime)), &app_ctx);
        let hub_peer = hub_peer.clone();
        Box::pin(async move {
            let resp: SsoEndSessionResponse = client
                .peer(&hub_peer)
                .timeout(timeout)
                .call(
                    MESH_METHOD_SSO_END_SESSION,
                    &SsoEndSessionRequest { ticket },
                )
                .await
                .map_err(|err| err.to_string())?;
            Ok(resp.ended)
        })
    }))
}

pub(crate) fn build_spoke_hook(
    mesh_runtime: Arc<MeshRuntime>,
    app_ctx: AppCtx,
    hub_peer: String,
    config: &FlySsoRevocationConfig,
    registrar: Option<&MeshHandlerRegistrar>,
    sso_runtime_evict: Weak<StatelessSsoRuntime>,
) -> MeshRevocationHook {
    let cache = Arc::new(SpokeRevocationCache::new(config));
    let timeout = config.timeout();
    if let Some(reg) = registrar {
        let push_cache = Arc::clone(&cache);
        reg.register_notify(
            MESH_TOPIC_SSO_REVOKED,
            move |_caller, event: SsoRevokedEvent| {
                let push_cache = Arc::clone(&push_cache);
                let sso_runtime_evict = sso_runtime_evict.clone();
                async move {
                    if let Some(rt) = sso_runtime_evict.upgrade() {
                        match &event {
                            SsoRevokedEvent::SessionRevoked {
                                user_id,
                                session_id,
                                ..
                            } => rt.evict_session(user_id, session_id),
                            SsoRevokedEvent::UserRevokedBefore { user_id, .. } => {
                                rt.evict_user(user_id);
                                rt.revoke_synced_roles(user_id).await;
                            }
                        }
                    }
                    push_cache.apply_push(event);
                    Ok(())
                }
            },
        );
    }
    MeshRevocationHook(Arc::new(move |claims| {
        let cache = Arc::clone(&cache);
        let mesh_runtime = Arc::clone(&mesh_runtime);
        let app_ctx = app_ctx.clone();
        let hub_peer = hub_peer.clone();
        let claims = claims.clone();
        Box::pin(async move {
            cache
                .check_with(&claims, |req| async move {
                    let client = MeshClient::new(Some(mesh_runtime), &app_ctx);
                    let resp: SsoCheckRevocationResponse = client
                        .peer(&hub_peer)
                        .timeout(timeout)
                        .call(MESH_METHOD_SSO_CHECK_REVOCATION, &req)
                        .await
                        .map_err(|err| err.to_string())?;
                    Ok(resp.revoked)
                })
                .await
        })
    }))
}
