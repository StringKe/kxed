use super::wire::{SingleFrameManifest, SingleFrameManifestAck};
use super::{
    AppAuthzManifest, AuthSyncHub, AuthzInvalidationEvent, AuthzInvalidationFailure,
    AuthzInvalidationReport, MESH_METHOD_MANIFEST_STATUS, MESH_METHOD_PULL_DELTA,
    MESH_METHOD_REGISTER_MANIFEST, MESH_METHOD_VERIFY_PAT, MESH_TOPIC_INVALIDATE,
    ManifestStatusRequest, PullDeltaRequest, RegisterManifestAck, RegisterManifestOpen,
    VerifyPatRequest,
};
use futures_util::stream::{self, StreamExt as _};
use kxed_core::AppErr;
use kxed_core::http::StatusCode;
use std::collections::BTreeSet;
use std::sync::Arc;

const INVALIDATION_FANOUT_CONCURRENCY: usize = 16;

impl AuthSyncHub {
    /// 在 `MeshHandlerRegistrar` 上自动注册 Hub 侧流式 `register_manifest`、`manifest_status`、`pull_delta` 与 `verify_pat` 处理器。
    /// 若配置了 `allowed_peers`，四项处理器统一受声明式方法级 Peer ACL 约束（fail-closed）。
    pub(crate) fn install_mesh_handlers(
        hub: &Arc<Self>,
        registrar: &crate::mesh::plugin::MeshHandlerRegistrar,
    ) {
        if let Some(allowed) = hub.allowed_peers.read().clone() {
            registrar.set_allowed_peers(MESH_METHOD_REGISTER_MANIFEST, allowed.iter().cloned());
            registrar.set_allowed_peers(MESH_METHOD_MANIFEST_STATUS, allowed.iter().cloned());
            registrar.set_allowed_peers(MESH_METHOD_PULL_DELTA, allowed.iter().cloned());
            registrar.set_allowed_peers(MESH_METHOD_VERIFY_PAT, allowed);
        }

        let hub_reg = Arc::clone(hub);
        registrar.register_stream(
            MESH_METHOD_REGISTER_MANIFEST,
            move |caller, open: RegisterManifestOpen, mut stream| {
                let hub = Arc::clone(&hub_reg);
                async move {
                    if caller.peer_slug != open.app_slug {
                        tracing::warn!(
                            target: "kxed::auth::sync",
                            peer_slug = %caller.peer_slug,
                            manifest_app_slug = %open.app_slug,
                            "rejected forged auth manifest stream open from mismatched mesh peer"
                        );
                        return Err(AppErr::new(
                            StatusCode::FORBIDDEN,
                            format!(
                                "mesh peer `{}` is not allowed to register manifest for app `{}`",
                                caller.peer_slug, open.app_slug
                            ),
                        )
                        .with_code("mesh_manifest_peer_mismatch"));
                    }
                    let manifest = super::wire::receive_manifest(&mut stream)
                        .await
                        .map_err(AppErr::from)?;
                    if caller.peer_slug != manifest.app_slug || open.app_slug != manifest.app_slug {
                        tracing::warn!(
                            target: "kxed::auth::sync",
                            peer_slug = %caller.peer_slug,
                            open_app_slug = %open.app_slug,
                            manifest_app_slug = %manifest.app_slug,
                            "rejected auth manifest payload with mismatched app_slug"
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
                    let actual_digest = manifest.digest();
                    if !open.digest.is_empty() && open.digest != actual_digest {
                        return Err(AppErr::new(
                            StatusCode::BAD_REQUEST,
                            format!(
                                "manifest digest mismatch: header `{}` != payload `{actual_digest}`",
                                open.digest
                            ),
                        )
                        .with_code("mesh_manifest_digest_mismatch"));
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
                    let ack = RegisterManifestAck {
                        accepted: true,
                        revision,
                        authority_id: Some(authority_id),
                        manifest_digest: Some(actual_digest),
                    };
                    super::wire::send_manifest_ack(&stream, &ack)
                        .await
                        .map_err(AppErr::from)
                }
            },
        );

        let hub_reg_legacy = Arc::clone(hub);
        // 滚动发布期兼容旧 Spoke 发起的单帧 register_manifest RPC（calls 与 streams 分表注册并共用同一份 Peer ACL）。
        registrar.register_call(
            MESH_METHOD_REGISTER_MANIFEST,
            move |caller, legacy: SingleFrameManifest| {
                let hub = Arc::clone(&hub_reg_legacy);
                async move {
                    if caller.peer_slug != legacy.app_slug {
                        tracing::warn!(
                            target: "kxed::auth::sync",
                            peer_slug = %caller.peer_slug,
                            manifest_app_slug = %legacy.app_slug,
                            "rejected forged legacy auth manifest registration from mismatched mesh peer"
                        );
                        return Err(AppErr::new(
                            StatusCode::FORBIDDEN,
                            format!(
                                "mesh peer `{}` is not allowed to register manifest for app `{}`",
                                caller.peer_slug, legacy.app_slug
                            ),
                        )
                        .with_code("mesh_manifest_peer_mismatch"));
                    }
                    let manifest = AppAuthzManifest::from(legacy);
                    hub.register_manifest_persisted(
                        manifest,
                        &kxed_core::audit::Actor::system(),
                        "mesh spoke legacy manifest registration",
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
                    Ok(SingleFrameManifestAck {
                        accepted: true,
                        revision,
                        authority_id: Some(authority_id),
                    })
                }
            },
        );

        let hub_status = Arc::clone(hub);
        registrar.register_call(
            MESH_METHOD_MANIFEST_STATUS,
            move |caller, req: ManifestStatusRequest| {
                let hub = Arc::clone(&hub_status);
                async move {
                    if caller.peer_slug != req.app_slug {
                        return Err(AppErr::new(
                            StatusCode::FORBIDDEN,
                            format!(
                                "mesh peer `{}` is not allowed to query manifest status for app `{}`",
                                caller.peer_slug, req.app_slug
                            ),
                        )
                        .with_code("mesh_manifest_peer_mismatch"));
                    }
                    hub.manifest_status(&req.app_slug)
                        .await
                        .map_err(AppErr::from)
                }
            },
        );

        let hub_pull = Arc::clone(hub);
        registrar.register_stream(
            MESH_METHOD_PULL_DELTA,
            move |caller, req: PullDeltaRequest, stream| {
                let hub = Arc::clone(&hub_pull);
                async move {
                    let app_filter =
                        (!caller.peer_slug.trim().is_empty()).then_some(caller.peer_slug.as_str());
                    let delta = hub
                        .export_delta_for_app(req.since_revision, app_filter)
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

    fn collect_invalidation_targets(
        mesh: &crate::mesh::MeshClient,
        manifests: &std::collections::BTreeMap<String, AppAuthzManifest>,
    ) -> BTreeSet<String> {
        let mut peer_slugs: BTreeSet<String> = mesh.peers().into_iter().map(|p| p.slug).collect();
        for slug in manifests.keys() {
            peer_slugs.insert(slug.clone());
        }
        if let Some(local_slug) = mesh.local_slug() {
            peer_slugs.remove(local_slug);
        }
        peer_slugs
    }

    #[cfg(all(test, feature = "auth-sync"))]
    pub(crate) fn invalidation_target_peers(&self) -> BTreeSet<String> {
        let Some(mesh) = self.mesh.read().clone() else {
            return BTreeSet::new();
        };
        Self::collect_invalidation_targets(&mesh, &self.manifests.read())
    }

    /// 经由 Mesh 向全部在线 Spoke 服务的全部健康副本并发扇出 [`AuthzInvalidationEvent`]（自动跳过本机 `local_slug` 与排水实例）。
    pub async fn broadcast_invalidation(
        &self,
        event: &AuthzInvalidationEvent,
    ) -> AuthzInvalidationReport {
        let mesh = self.mesh.read().clone();
        let Some(mesh) = mesh else {
            return AuthzInvalidationReport::default();
        };
        let peer_slugs = Self::collect_invalidation_targets(&mesh, &self.manifests.read());
        if peer_slugs.is_empty() {
            return AuthzInvalidationReport::default();
        }
        let revision = event.revision;
        let outcomes: Vec<(
            String,
            Result<crate::mesh::MeshBroadcastReport, crate::mesh::MeshError>,
        )> = stream::iter(peer_slugs)
            .map(|slug| {
                let mesh = mesh.clone();
                async move {
                    let res = mesh
                        .peer(&slug)
                        .broadcast_all(MESH_TOPIC_INVALIDATE, event)
                        .await;
                    (slug, res)
                }
            })
            .buffer_unordered(INVALIDATION_FANOUT_CONCURRENCY)
            .collect()
            .await;

        let mut report = AuthzInvalidationReport::default();
        for (slug, res) in outcomes {
            match res {
                Ok(peer_report) => {
                    report.total_instances += peer_report.total;
                    report.delivered_instances += peer_report.delivered;
                    report.skipped_draining += peer_report.skipped_draining;
                    if peer_report.delivered > 0 {
                        report.delivered_peers += 1;
                    }
                    for failure in peer_report.failed {
                        tracing::warn!(
                            target: "kxed::auth::sync",
                            peer = %slug,
                            instance = %failure.instance_id,
                            revision,
                            error = %failure.error,
                            "failed to broadcast authz invalidation to peer instance"
                        );
                        report.failed.push(AuthzInvalidationFailure {
                            peer: slug.clone(),
                            instance_id: Some(failure.instance_id),
                            error: failure.error.to_string(),
                        });
                    }
                }
                Err(err @ crate::mesh::MeshError::PeerDraining { .. }) => {
                    tracing::debug!(
                        target: "kxed::auth::sync",
                        peer = %slug,
                        revision,
                        error = %err,
                        "skipped authz invalidation broadcast for draining peer"
                    );
                    report.failed.push(AuthzInvalidationFailure {
                        peer: slug,
                        instance_id: None,
                        error: err.to_string(),
                    });
                }
                Err(err) => {
                    tracing::warn!(
                        target: "kxed::auth::sync",
                        peer = %slug,
                        revision,
                        error = %err,
                        "failed to broadcast authz invalidation to peer"
                    );
                    report.failed.push(AuthzInvalidationFailure {
                        peer: slug,
                        instance_id: None,
                        error: err.to_string(),
                    });
                }
            }
        }
        report.failed.sort_by(|a, b| {
            a.peer
                .cmp(&b.peer)
                .then_with(|| a.instance_id.cmp(&b.instance_id))
        });
        report
    }
}
