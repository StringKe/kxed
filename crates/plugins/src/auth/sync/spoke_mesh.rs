use super::wire::{SingleFrameManifest, SingleFrameManifestAck, StreamManifestError};
use super::{
    AuthSyncSpoke, AuthzDeltaSnapshot, AuthzInvalidationEvent, MESH_METHOD_MANIFEST_STATUS,
    MESH_METHOD_PULL_DELTA, MESH_METHOD_REGISTER_MANIFEST, MESH_METHOD_VERIFY_PAT,
    MESH_TOPIC_INVALIDATE, ManifestStatusRequest, ManifestStatusResponse, PullDeltaRequest,
    RegisterManifestAck, RegisterManifestOpen, VerifyPatRequest, VerifyPatResponse,
    map_mesh_pat_error,
};
use crate::auth::engine::store::{is_authority_switched, normalize_authority_id};
use kxed_core::auth::AuthzError;
use std::sync::Arc;

impl AuthSyncSpoke {
    /// 绑定 Mesh 客户端，用于向 Hub 上报清单与拉取增量快照。
    pub fn attach_mesh(&self, mesh: crate::mesh::MeshClient) {
        *self.mesh.write() = Some(mesh);
    }

    pub fn has_mesh(&self) -> bool {
        self.mesh.read().is_some()
    }

    /// 经由 Mesh 向 Hub 上报本应用的 [`super::AppAuthzManifest`]，并记录已接受清单的 Hub 权威实例标识。
    pub async fn register_manifest_via_mesh(&self) -> Result<RegisterManifestAck, AuthzError> {
        let _guard = self.register_lock.lock().await;
        self.send_manifest_registration().await
    }

    /// 幂等地确保清单已向当前 Hub 权威实例注册：已向当前实例注册时直接返回 `Ok(None)` 不发 RPC，
    /// 尚未注册或检测到 Hub 权威实例切换失效时才发送一次注册请求（并发调用串行去重）。
    pub async fn ensure_manifest_registered_via_mesh(
        &self,
    ) -> Result<Option<RegisterManifestAck>, AuthzError> {
        if self.is_manifest_registered() {
            return Ok(None);
        }
        let _guard = self.register_lock.lock().await;
        if self.is_manifest_registered() {
            return Ok(None);
        }
        self.send_manifest_registration().await.map(Some)
    }

    async fn send_manifest_registration(&self) -> Result<RegisterManifestAck, AuthzError> {
        let mesh = self.mesh.read().clone().ok_or_else(|| {
            AuthzError::Unavailable("auth::sync spoke mesh client is not attached".to_owned())
        })?;
        let open = RegisterManifestOpen {
            app_slug: self.manifest.app_slug.clone(),
            build_version: self.manifest.build_version.clone(),
            digest: self.local_digest.clone(),
        };
        let limit = mesh.default_call_timeout().ok_or_else(|| {
            AuthzError::Unavailable("auth::sync spoke mesh runtime is not started".to_owned())
        })?;
        let stream_register = async {
            let stream = match mesh
                .peer(&self.hub_peer)
                .open_stream(MESH_METHOD_REGISTER_MANIFEST, &open)
                .await
            {
                Ok(stream) => stream,
                Err(crate::mesh::MeshError::MethodNotFound { .. }) => {
                    return Err(StreamManifestError::MethodNotFound);
                }
                Err(crate::mesh::MeshError::Remote { code, .. })
                    if code == "mesh_method_not_found" =>
                {
                    return Err(StreamManifestError::MethodNotFound);
                }
                Err(err) => {
                    return Err(StreamManifestError::Other(AuthzError::Unavailable(
                        format!("register manifest via mesh failed: {err}"),
                    )));
                }
            };
            super::wire::send_manifest_and_recv_ack(stream, &self.manifest).await
        };
        let stream_result = tokio::time::timeout(limit, stream_register)
            .await
            .map_err(|_| {
                StreamManifestError::Other(AuthzError::Unavailable(format!(
                    "register manifest via mesh exceeded {limit:?}"
                )))
            });

        let result: Result<RegisterManifestAck, AuthzError> = match stream_result {
            Ok(Ok(ack)) => Ok(ack),
            Ok(Err(StreamManifestError::MethodNotFound)) => {
                // 对端为尚未升级流式注册的旧 Hub：自动回落单帧兼容 RPC，确保滚动发布零中断。
                let has_scoped_templates = self
                    .manifest
                    .role_templates
                    .iter()
                    .any(|tpl| tpl.scope_type.is_some() || tpl.policy_template.is_some());
                if has_scoped_templates {
                    tracing::warn!(
                        target: "kxed::auth::sync",
                        app_slug = %self.manifest.app_slug,
                        hub_peer = %self.hub_peer,
                        "hub does not support streaming manifest registration; falling back to legacy single-frame RPC without scope_type/policy_template"
                    );
                } else {
                    tracing::info!(
                        target: "kxed::auth::sync",
                        app_slug = %self.manifest.app_slug,
                        hub_peer = %self.hub_peer,
                        "hub does not support streaming manifest registration; falling back to legacy single-frame RPC"
                    );
                }
                let legacy_req = SingleFrameManifest::from(&self.manifest);
                mesh.peer(&self.hub_peer)
                    .call::<SingleFrameManifest, SingleFrameManifestAck>(
                        MESH_METHOD_REGISTER_MANIFEST,
                        &legacy_req,
                    )
                    .await
                    .map(RegisterManifestAck::from)
                    .map_err(|err| {
                        AuthzError::Unavailable(format!(
                            "legacy register manifest fallback via mesh failed: {err}"
                        ))
                    })
            }
            Ok(Err(StreamManifestError::Other(err))) | Err(StreamManifestError::Other(err)) => {
                Err(err)
            }
            Err(StreamManifestError::MethodNotFound) => unreachable!(),
        };

        match result {
            Ok(ack) => {
                if ack.accepted {
                    self.mark_manifest_registered_with_digest(
                        ack.authority_id.as_deref(),
                        ack.manifest_digest.as_deref(),
                    );
                }
                Ok(ack)
            }
            Err(err) => {
                self.record_manifest_register_failure(&err.to_string());
                Err(err)
            }
        }
    }

    /// 经由 Mesh 向 Hub 查询当前应用的清单持久化与摘要状态（用于对账与排障）。
    pub async fn query_hub_manifest_status_via_mesh(
        &self,
    ) -> Result<ManifestStatusResponse, AuthzError> {
        let mesh = self.mesh.read().clone().ok_or_else(|| {
            AuthzError::Unavailable("auth::sync spoke mesh client is not attached".to_owned())
        })?;
        mesh.peer(&self.hub_peer)
            .call(
                MESH_METHOD_MANIFEST_STATUS,
                &ManifestStatusRequest {
                    app_slug: self.manifest.app_slug.clone(),
                },
            )
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("query hub manifest status via mesh failed: {err}"))
            })
    }

    async fn pull_delta_via_mesh(
        &self,
        mesh: &crate::mesh::MeshClient,
        since_revision: u64,
    ) -> Result<AuthzDeltaSnapshot, AuthzError> {
        let pull = async {
            let stream = mesh
                .peer(&self.hub_peer)
                .open_stream(MESH_METHOD_PULL_DELTA, &PullDeltaRequest { since_revision })
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("pull delta via mesh failed: {err}"))
                })?;
            super::wire::receive_snapshot(stream).await
        };
        let limit = mesh.default_call_timeout().ok_or_else(|| {
            AuthzError::Unavailable("auth::sync spoke mesh runtime is not started".to_owned())
        })?;
        tokio::time::timeout(limit, pull).await.map_err(|_| {
            AuthzError::Unavailable(format!("pull delta via mesh exceeded {limit:?}"))
        })?
    }

    /// 经由 Mesh 向 Hub 拉取最新全量/增量快照并应用到本地引擎；返回是否有新版本或新权威源被应用。
    pub async fn sync_once_via_mesh(&self) -> Result<bool, AuthzError> {
        let mesh = self.mesh.read().clone().ok_or_else(|| {
            AuthzError::Unavailable("auth::sync spoke mesh client is not attached".to_owned())
        })?;
        let (store_auth, store_rev) = self.authorizer.store().authoritative_state().await?;
        let authz_auth = self.authorizer.authority_id();
        let authz_rev = self.authorizer.revision();
        let since_revision = if is_authority_switched(store_auth.as_deref(), authz_auth.as_deref())
        {
            0
        } else {
            authz_rev.min(store_rev)
        };
        let mut delta = self.pull_delta_via_mesh(&mesh, since_revision).await?;
        let authority_switched =
            is_authority_switched(store_auth.as_deref(), delta.authority_id.as_deref())
                || is_authority_switched(authz_auth.as_deref(), delta.authority_id.as_deref());
        if authority_switched && !delta.is_full {
            // 检测到 Hub 权威实例切换，先完整拉回新实例全量快照，再进入本地原子替换。
            delta = self.pull_delta_via_mesh(&mesh, 0).await?;
            if !delta.is_full {
                return Err(AuthzError::Unavailable(
                    "hub authority switched but returned a non-full snapshot for since_revision=0"
                        .to_owned(),
                ));
            }
        }
        let need_record_authority = (store_auth.is_none() || authz_auth.is_none())
            && normalize_authority_id(delta.authority_id.as_deref()).is_some();
        let mut applied = if !authority_switched && delta.revision <= since_revision {
            if need_record_authority {
                self.apply_delta(&delta).await?;
            } else {
                self.reconcile_manifest_authority(delta.authority_id.as_deref());
            }
            false
        } else {
            self.apply_delta(&delta).await?;
            true
        };

        // 检测到 Hub 换实例导致已注册清单失效时，立即自动、幂等重注册并拉回新物化的增量版本。
        if self.should_reregister_manifest() {
            if let Some(ack) = self.ensure_manifest_registered_via_mesh().await? {
                tracing::info!(
                    target: "kxed::auth::sync",
                    app_slug = %self.manifest.app_slug,
                    authority_id = ack.authority_id.as_deref().unwrap_or(""),
                    revision = ack.revision,
                    "re-registered spoke authz manifest after hub authority switch"
                );
                if ack.revision > delta.revision {
                    let post = self.pull_delta_via_mesh(&mesh, delta.revision).await?;
                    self.apply_delta(&post).await?;
                    applied = true;
                }
            }
        }
        Ok(applied)
    }

    /// 经由 Mesh 向 Hub 远程验签个人 API 令牌（PAT）；空令牌返 401，网络/存储故障 fail-closed 返 503。
    pub async fn verify_pat(
        &self,
        raw_token: &str,
    ) -> Result<VerifyPatResponse, kxed_core::AppErr> {
        let token = raw_token.trim();
        if token.is_empty() {
            return Err(kxed_core::AppErr::unauthorized());
        }
        let mesh = self.mesh.read().clone().ok_or_else(|| {
            kxed_core::AppErr::new(
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "auth::sync spoke mesh client is not attached",
            )
            .with_code("auth_unavailable")
        })?;
        mesh.peer(&self.hub_peer)
            .call::<VerifyPatRequest, VerifyPatResponse>(
                MESH_METHOD_VERIFY_PAT,
                &VerifyPatRequest {
                    token: token.to_owned(),
                },
            )
            .await
            .map_err(map_mesh_pat_error)
    }

    /// 经由 Mesh 向 Hub 远程验签 PAT 并强制校验产品级粗粒度能力码（不足返 403）。
    pub async fn verify_pat_with_ability(
        &self,
        raw_token: &str,
        required_ability: &str,
    ) -> Result<VerifyPatResponse, kxed_core::AppErr> {
        let resp = self.verify_pat(raw_token).await?;
        if !resp.has_ability(required_ability) {
            return Err(kxed_core::AppErr::forbidden());
        }
        Ok(resp)
    }

    /// 在 `MeshHandlerRegistrar` 上自动注册 Spoke 侧 `invalidate` 通知处理器（通过方法级 Peer ACL 锁定仅接收 `hub_peer`）。
    pub(crate) fn install_mesh_handlers(
        spoke: &Arc<Self>,
        registrar: &crate::mesh::plugin::MeshHandlerRegistrar,
    ) {
        let spoke_inv = Arc::clone(spoke);
        registrar.register_notify_with_peers(
            MESH_TOPIC_INVALIDATE,
            [spoke.hub_peer.clone()],
            move |_caller, event: AuthzInvalidationEvent| {
                let spoke = Arc::clone(&spoke_inv);
                async move {
                    let (store_auth, store_rev) = spoke
                        .authorizer
                        .store()
                        .authoritative_state()
                        .await
                        .map_err(kxed_core::AppErr::from)?;
                    let authz_auth = spoke.authorizer.authority_id();
                    let authz_rev = spoke.authorizer.revision();
                    let authority_switched =
                        is_authority_switched(store_auth.as_deref(), event.authority_id.as_deref())
                            || is_authority_switched(
                                authz_auth.as_deref(),
                                event.authority_id.as_deref(),
                            );
                    let need_record_authority = store_auth.is_none()
                        && normalize_authority_id(event.authority_id.as_deref()).is_some();
                    if authority_switched
                        || need_record_authority
                        || event.revision > authz_rev.min(store_rev)
                    {
                        spoke
                            .sync_once_via_mesh()
                            .await
                            .map_err(kxed_core::AppErr::from)?;
                    }
                    Ok(())
                }
            },
        );
    }
}
