//! `plugins::auth::sync`：可选 Mesh 分布式同步适配器（仅在启用 Mesh 时激活）。
//!
//! 替代原 `plugins::mesh::iam`，不承担任何独立授权判定或 `QuadPolicy` 逻辑，
//! 仅负责：
//! 1. Spoke 向 Hub 上报 [`AppAuthzManifest`]（应用标识、Schema 片段、动作清单、构建版本）；
//! 2. Hub 向 Spoke 下发增量实体/策略快照（带单调递增 `revision`）；
//! 3. 授权变更后的版本化失效广播与 Spoke 本地 `CedarAuthorizer` 原子热刷新。

use crate::auth::engine::{CedarAuthorizer, StoredEdge, StoredEntity, StoredPolicy};
use kxed_core::auth::{AuthzError, EntityUid, SchemaFragment};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use parking_lot::RwLock;

/// Mesh 同步模式（对应 `[auth.sync] mode`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthSyncMode {
    /// 单机模式：不启用 Mesh 同步。
    #[default]
    Standalone,
    /// Hub 权威节点：接收 Spoke 清单、下发增量快照并广播失效事件。
    Hub,
    /// Spoke 从节点：启动上报清单、拉取增量快照并监听失效广播。
    Spoke,
}

/// `[auth.sync]` 同步子配置。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AuthSyncConfig {
    #[serde(default)]
    pub mode: AuthSyncMode,
    /// Spoke 指向 Hub 的 Mesh peer 名称（默认 `"hub"`）。
    #[serde(default)]
    pub hub_peer: Option<String>,
    /// 兜底版本对账周期（秒，默认 30）。
    #[serde(default = "default_reconcile_interval_secs")]
    pub reconcile_interval_secs: u64,
}

fn default_reconcile_interval_secs() -> u64 {
    30
}

/// Spoke 启动时上报给 Hub 的应用授权自声明清单。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppAuthzManifest {
    pub app_slug: String,
    pub build_version: String,
    pub schema_fragment: SchemaFragment,
    pub action_ids: Vec<String>,
}

/// Hub 下发给 Spoke 的增量同步快照。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthzDeltaSnapshot {
    pub revision: u64,
    pub entities: Vec<StoredEntity>,
    pub edges: Vec<StoredEdge>,
    pub policies: Vec<StoredPolicy>,
}

/// Hub 广播的版本化失效通知。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthzInvalidationEvent {
    pub revision: u64,
    pub affected_entities: Vec<EntityUid>,
    pub policy_changed: bool,
}

/// Mesh 同步 RPC 方法名与通知主题常量。
pub const MESH_METHOD_REGISTER_MANIFEST: &str = "auth.sync.register_manifest";
pub const MESH_METHOD_PULL_DELTA: &str = "auth.sync.pull_delta";
pub const MESH_TOPIC_INVALIDATE: &str = "auth.sync.invalidate";

/// Hub 侧同步协调器：维护已注册 Spoke 清单并生成增量快照与失效事件。
pub struct AuthSyncHub {
    manifests: RwLock<BTreeMap<String, AppAuthzManifest>>,
    authorizer: Arc<CedarAuthorizer>,
}

impl AuthSyncHub {
    pub fn new(authorizer: Arc<CedarAuthorizer>) -> Self {
        Self {
            manifests: RwLock::new(BTreeMap::new()),
            authorizer,
        }
    }

    /// 登记或更新 Spoke 上报的 [`AppAuthzManifest`]。
    pub fn register_manifest(&self, manifest: AppAuthzManifest) {
        self.manifests
            .write()
            .insert(manifest.app_slug.clone(), manifest);
    }

    /// 列出全部已上报的 Spoke 清单。
    pub fn manifests(&self) -> Vec<AppAuthzManifest> {
        self.manifests.read().values().cloned().collect()
    }

    /// 构造带当前权威版本号的失效事件，供 Mesh 广播给全部 Spoke。
    pub async fn build_invalidation(
        &self,
        affected_entities: Vec<EntityUid>,
        policy_changed: bool,
    ) -> Result<AuthzInvalidationEvent, AuthzError> {
        let revision = self.authorizer.store().current_revision().await?;
        Ok(AuthzInvalidationEvent {
            revision,
            affected_entities,
            policy_changed,
        })
    }

    /// 拉取大于 `since_revision` 的策略增量快照。
    pub async fn export_delta(&self, since_revision: u64) -> Result<AuthzDeltaSnapshot, AuthzError> {
        let revision = self.authorizer.store().current_revision().await?;
        if revision <= since_revision {
            return Ok(AuthzDeltaSnapshot {
                revision,
                ..AuthzDeltaSnapshot::default()
            });
        }
        let policies = self.authorizer.store().list_policies().await?;
        Ok(AuthzDeltaSnapshot {
            revision,
            entities: Vec::new(),
            edges: Vec::new(),
            policies,
        })
    }
}

/// Spoke 侧同步适配器：应用来自 Hub 的增量快照并原子刷新本地 `CedarAuthorizer`。
pub struct AuthSyncSpoke {
    manifest: AppAuthzManifest,
    authorizer: Arc<CedarAuthorizer>,
}

impl AuthSyncSpoke {
    pub fn new(manifest: AppAuthzManifest, authorizer: Arc<CedarAuthorizer>) -> Self {
        Self {
            manifest,
            authorizer,
        }
    }

    pub fn manifest(&self) -> &AppAuthzManifest {
        &self.manifest
    }

    /// 将 Hub 推送或拉取到的 [`AuthzDeltaSnapshot`] 原子应用到本地引擎。
    pub fn apply_delta(&self, delta: &AuthzDeltaSnapshot) -> Result<(), AuthzError> {
        if delta.revision <= self.authorizer.revision() {
            return Ok(());
        }
        if !delta.policies.is_empty() {
            let mut combined = String::new();
            for p in &delta.policies {
                if p.enabled {
                    combined.push_str(&p.source);
                    combined.push('\n');
                }
            }
            self.authorizer.reload_policies(&combined, delta.revision)?;
        }
        Ok(())
    }
}
