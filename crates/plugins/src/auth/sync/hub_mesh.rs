use super::{
    AppAuthzManifest, AuthSyncHub, PullDeltaRequest, RegisterManifestAck, VerifyPatRequest,
    MESH_METHOD_PULL_DELTA, MESH_METHOD_REGISTER_MANIFEST, MESH_METHOD_VERIFY_PAT,
};
use axum::http::StatusCode;
use kxed_core::AppErr;
use std::sync::Arc;

impl AuthSyncHub {
    /// 在 `MeshHandlerRegistrar` 上自动注册 Hub 侧 `register_manifest`、`pull_delta` 与 `verify_pat` 处理器。
    /// 若配置了 `allowed_peers`，三项处理器统一受声明式方法级 Peer ACL 约束（fail-closed）。
    pub(crate) fn install_mesh_handlers(
        hub: &Arc<Self>,
        registrar: &crate::mesh::plugin::MeshHandlerRegistrar,
    ) {
        if let Some(allowed) = hub.allowed_peers.read().clone() {
            registrar.set_allowed_peers(MESH_METHOD_REGISTER_MANIFEST, allowed.iter().cloned());
            registrar.set_allowed_peers(MESH_METHOD_PULL_DELTA, allowed.iter().cloned());
            registrar.set_allowed_peers(MESH_METHOD_VERIFY_PAT, allowed);
        }

        let hub_reg = Arc::clone(hub);
        registrar.register_call(
            MESH_METHOD_REGISTER_MANIFEST,
            move |caller, manifest: AppAuthzManifest| {
                let hub = Arc::clone(&hub_reg);
                async move {
                    if caller.peer_slug != manifest.app_slug {
                        tracing::warn!(
                            target: "kxed::auth::sync",
                            peer_slug = %caller.peer_slug,
                            manifest_app_slug = %manifest.app_slug,
                            "rejected forged auth manifest registration from mismatched mesh peer"
                        );
                        return Err(AppErr::new(
                            StatusCode::FORBIDDEN,
                            format!(
                                "mesh peer `{}` is not allowed to register manifest for app `{}`",
                                caller.peer_slug, manifest.app_slug
                            ),
                        )
                        .with_code("mesh_manifest_peer_mismatch"));
                    }
                    hub.register_manifest_persisted(
                        manifest,
                        &kxed_core::audit::Actor::system(),
                        "mesh spoke manifest registration",
                    )
                    .await
                    .map_err(AppErr::from)?;
                    let authority_id = hub.authority_id().await.map_err(AppErr::from)?;
                    let revision = hub
                        .authorizer
                        .store()
                        .current_revision()
                        .await
                        .map_err(AppErr::from)?;
                    Ok(RegisterManifestAck {
                        accepted: true,
                        revision,
                        authority_id: Some(authority_id),
                    })
                }
            },
        );

        let hub_pull = Arc::clone(hub);
        registrar.register_stream(
            MESH_METHOD_PULL_DELTA,
            move |_caller, req: PullDeltaRequest, stream| {
                let hub = Arc::clone(&hub_pull);
                async move {
                    let delta = hub
                        .export_delta(req.since_revision)
                        .await
                        .map_err(AppErr::from)?;
                    super::wire::send_snapshot(&stream, &delta)
                        .await
                        .map_err(AppErr::from)
                }
            },
        );

        let hub_pat = Arc::clone(hub);
        registrar.register_call(
            MESH_METHOD_VERIFY_PAT,
            move |caller, req: VerifyPatRequest| {
                let hub = Arc::clone(&hub_pat);
                async move {
                    if caller.peer_slug.trim().is_empty() {
                        return Err(AppErr::forbidden().with_code("mesh_peer_forbidden"));
                    }
                    let verifier = hub.pat_verifier.read().clone().ok_or_else(|| {
                        AppErr::new(
                            StatusCode::SERVICE_UNAVAILABLE,
                            "PAT verifier is not configured on auth sync hub",
                        )
                        .with_code("auth_unavailable")
                    })?;
                    verifier.verify(&caller.peer_slug, &req.token).await
                }
            },
        );
    }
}
