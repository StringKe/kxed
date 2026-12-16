#[cfg(feature = "mesh")]
use super::{
    map_mesh_pat_error, AuthzInvalidationEvent, PullDeltaRequest, RegisterManifestAck,
    VerifyPatRequest, VerifyPatResponse, MESH_METHOD_PULL_DELTA, MESH_METHOD_REGISTER_MANIFEST,
    MESH_METHOD_VERIFY_PAT, MESH_TOPIC_INVALIDATE,
};
use super::{AppAuthzManifest, AuthzDeltaSnapshot};
use crate::auth::engine::{CedarAuthorizer, StoreDelta};
use kxed_core::auth::{AuthzError, BoxFuture};
use parking_lot::RwLock;
use std::sync::Arc;

type FullSnapshotHook = Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>;

/// Spoke 侧同步适配器：应用来自 Hub 的全量/增量快照并原子刷新本地 `EntityStore` 与 `CedarAuthorizer`。
pub struct AuthSyncSpoke {
    manifest: AppAuthzManifest,
    authorizer: Arc<CedarAuthorizer>,
    hub_peer: String,
    full_snapshot_hooks: RwLock<Vec<FullSnapshotHook>>,
    #[cfg(feature = "mesh")]
    mesh: RwLock<Option<crate::mesh::MeshClient>>,
}

impl AuthSyncSpoke {
    pub fn new(manifest: AppAuthzManifest, authorizer: Arc<CedarAuthorizer>) -> Self {
        Self {
            manifest,
            authorizer,
            hub_peer: "hub".to_owned(),
            full_snapshot_hooks: RwLock::new(Vec::new()),
            #[cfg(feature = "mesh")]
            mesh: RwLock::new(None),
        }
    }

    /// 全量快照会整表替换本地实体、边与策略，Spoke 本地写入方（如无状态 SSO 角色边）借此在替换后补回自己的数据。
    #[cfg(feature = "livecell-fly")]
    pub(crate) fn on_full_snapshot(
        &self,
        hook: impl Fn() -> BoxFuture<'static, ()> + Send + Sync + 'static,
    ) {
        self.full_snapshot_hooks.write().push(Arc::new(hook));
    }

    #[must_use]
    pub fn with_hub_peer(mut self, hub_peer: impl Into<String>) -> Self {
        self.hub_peer = hub_peer.into();
        self
    }

    pub fn hub_peer(&self) -> &str {
        &self.hub_peer
    }

    pub fn manifest(&self) -> &AppAuthzManifest {
        &self.manifest
    }

    pub fn authorizer(&self) -> &Arc<CedarAuthorizer> {
        &self.authorizer
    }

    /// 绑定 Mesh 客户端，用于向 Hub 上报清单与拉取增量快照。
    #[cfg(feature = "mesh")]
    pub fn attach_mesh(&self, mesh: crate::mesh::MeshClient) {
        *self.mesh.write() = Some(mesh);
    }

    #[cfg(feature = "mesh")]
    pub fn has_mesh(&self) -> bool {
        self.mesh.read().is_some()
    }

    /// 将 Hub 推送或拉取到的 [`AuthzDeltaSnapshot`] 原子应用到本地 `EntityStore` 与 `CedarAuthorizer`。
    pub async fn apply_delta(&self, delta: &AuthzDeltaSnapshot) -> Result<(), AuthzError> {
        let store_rev = self.authorizer.store().authoritative_revision().await?;
        let authz_rev = self.authorizer.revision();
        if delta.revision <= authz_rev && delta.revision <= store_rev {
            return Ok(());
        }

        let prepared = if !delta.policies.is_empty() || delta.is_full {
            let mut combined = self.authorizer.base_policies().to_owned();
            combined.push('\n');
            for p in &delta.policies {
                if p.enabled {
                    combined.push_str(&p.source);
                    combined.push('\n');
                }
            }
            Some(
                self.authorizer
                    .prepare_policies(&combined, delta.revision)?,
            )
        } else {
            None
        };

        {
            let _snapshot_guard = self.authorizer.write_snapshot_guard().await;
            let store_rev = self.authorizer.store().authoritative_revision().await?;
            let authz_rev = self.authorizer.revision();
            if delta.revision <= authz_rev && delta.revision <= store_rev {
                return Ok(());
            }

            let store_delta = StoreDelta::from(delta);
            self.authorizer.store().apply_delta(&store_delta).await?;

            if let Some(prepared) = prepared {
                self.authorizer.publish_prepared_policies(prepared);
            } else {
                self.authorizer.advance_revision(delta.revision);
            }
        }
        // 放掉快照写锁后再回调：回调里的写入要走普通 EntityStore 路径。
        // 存储层在水位未前进时会跳过整表替换，此时回调只是幂等重写。
        if delta.is_full {
            let hooks = self.full_snapshot_hooks.read().clone();
            for hook in hooks {
                hook().await;
            }
        }
        Ok(())
    }

    /// 经由 Mesh 向 Hub 上报本应用的 [`AppAuthzManifest`]。
    #[cfg(feature = "mesh")]
    pub async fn register_manifest_via_mesh(&self) -> Result<RegisterManifestAck, AuthzError> {
        let mesh = self.mesh.read().clone().ok_or_else(|| {
            AuthzError::Unavailable("auth::sync spoke mesh client is not attached".to_owned())
        })?;
        mesh.peer(&self.hub_peer)
            .call(MESH_METHOD_REGISTER_MANIFEST, &self.manifest)
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("register manifest via mesh failed: {err}"))
            })
    }

    /// 经由 Mesh 向 Hub 拉取最新全量/增量快照并应用到本地引擎；返回是否有新版本被应用。
    #[cfg(feature = "mesh")]
    pub async fn sync_once_via_mesh(&self) -> Result<bool, AuthzError> {
        let mesh = self.mesh.read().clone().ok_or_else(|| {
            AuthzError::Unavailable("auth::sync spoke mesh client is not attached".to_owned())
        })?;
        let since_revision = self
            .authorizer
            .revision()
            .min(self.authorizer.store().authoritative_revision().await?);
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
        let delta = tokio::time::timeout(limit, pull).await.map_err(|_| {
            AuthzError::Unavailable(format!("pull delta via mesh exceeded {limit:?}"))
        })??;
        if delta.revision <= since_revision {
            return Ok(false);
        }
        self.apply_delta(&delta).await?;
        Ok(true)
    }

    /// 经由 Mesh 向 Hub 远程验签个人 API 令牌（PAT）；空令牌返 401，网络/存储故障 fail-closed 返 503。
    #[cfg(feature = "mesh")]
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
    #[cfg(feature = "mesh")]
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
    #[cfg(feature = "mesh")]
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
                    let store_rev = spoke
                        .authorizer
                        .store()
                        .authoritative_revision()
                        .await
                        .map_err(kxed_core::AppErr::from)?;
                    if event.revision > spoke.authorizer.revision().min(store_rev) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::engine::{
        CedarAuthorizer, EntityStore, MemoryEntityStore, StoredEntity, StoredPolicy,
    };
    use kxed_core::auth::{
        ActionSchema, Authorizer, AuthzRequest, EntityTypeSchema, EntityUid, SchemaFragment,
        SchemaRegistry,
    };
    use std::collections::BTreeMap;

    #[tokio::test]
    async fn apply_delta_full_with_empty_policies_clears_memory_store_and_authorizer() {
        let mut reg = SchemaRegistry::new();
        reg.register_entity(EntityTypeSchema::new("User")).unwrap();
        reg.register_entity(EntityTypeSchema::new("Doc")).unwrap();
        reg.register_action(ActionSchema {
            id: "Doc::Action::\"Read\"".to_owned(),
            namespace: "Doc".to_owned(),
            name: "Read".to_owned(),
            principal_types: vec!["User".to_owned()],
            resource_types: vec!["Doc".to_owned()],
            read: true,
            write: false,
            sensitive: false,
        })
        .unwrap();

        let store = Arc::new(MemoryEntityStore::new());
        let policy_src =
            r#"@id("allow-read") permit(principal, action == Doc::Action::"Read", resource);"#;
        let authz = Arc::new(CedarAuthorizer::build(&reg, "", store.clone()).unwrap());
        let manifest = AppAuthzManifest {
            app_slug: "app-a".to_owned(),
            build_version: "1.0.0".to_owned(),
            schema_fragment: SchemaFragment::new(None),
            action_ids: vec!["Doc::Read".to_owned()],
            display_name: None,
            admin_url: None,
            role_templates: Vec::new(),
        };
        let spoke = AuthSyncSpoke::new(manifest, Arc::clone(&authz));

        let user = EntityUid::new("User", "u1").unwrap();
        let doc = EntityUid::new("Doc", "d1").unwrap();
        let full_v1 = AuthzDeltaSnapshot {
            revision: 1,
            is_full: true,
            entities: vec![
                StoredEntity::new(user.clone()),
                StoredEntity::new(doc.clone()),
            ],
            edges: Vec::new(),
            policies: vec![StoredPolicy {
                id: "allow-read".to_owned(),
                source: policy_src.to_owned(),
                revision: 1,
                enabled: true,
            }],
            deleted_entities: Vec::new(),
            deleted_edges: Vec::new(),
        };
        spoke.apply_delta(&full_v1).await.unwrap();

        let req = AuthzRequest::new(user.clone(), "Doc::Action::\"Read\"")
            .with_resource(doc.clone(), BTreeMap::new());
        assert!(authz.inspect(&req).await.unwrap().allowed);

        let full_v2_empty_policies = AuthzDeltaSnapshot {
            revision: 2,
            is_full: true,
            entities: vec![StoredEntity::new(user), StoredEntity::new(doc)],
            edges: Vec::new(),
            policies: Vec::new(),
            deleted_entities: Vec::new(),
            deleted_edges: Vec::new(),
        };
        spoke.apply_delta(&full_v2_empty_policies).await.unwrap();

        assert!(
            store.list_policies().await.unwrap().is_empty(),
            "full snapshot with empty policies must clear MemoryEntityStore policies"
        );
        assert!(
            !authz.inspect(&req).await.unwrap().allowed,
            "full snapshot with empty policies must revoke stale Cedar permit policies"
        );
        assert_eq!(authz.revision(), 2);
    }
}
