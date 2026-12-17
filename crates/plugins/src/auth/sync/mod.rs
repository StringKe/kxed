//! `plugins::auth::sync`：可选 Mesh 分布式同步适配器（仅在启用 Mesh 时激活）。
//! 负责 Spoke 清单上报、Hub 增量快照下发及授权变更版本化失效广播。

mod hub;
#[cfg(feature = "mesh")]
mod hub_mesh;
mod materialize;
mod pat;
mod spoke;
#[cfg(feature = "mesh")]
mod spoke_mesh;
#[cfg(feature = "mesh")]
mod wire;

pub use hub::AuthSyncHub;
pub use materialize::{
    AppRoleManifestMaterializer, AppRoleMaterializeConfig, ManifestMaterializer,
};
#[cfg(feature = "mesh")]
pub use pat::map_mesh_pat_error;
pub use pat::{
    parse_bearer_header, AuthSessionsPatVerifier, HubPatVerifier, SubjectActiveCheck,
    VerifyPatRequest, VerifyPatResponse, MESH_METHOD_VERIFY_PAT,
};
pub use spoke::AuthSyncSpoke;

use crate::auth::engine::{StoreDelta, StoredEdge, StoredEntity, StoredPolicy};
use kxed_core::auth::{EntityUid, SchemaFragment};
use serde::{Deserialize, Serialize};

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

/// Spoke 在 [`AppAuthzManifest`] 中声明的角色模板，供 Hub 持久化、展示与自动建角色。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleTemplateManifest {
    pub role_key: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub actions: Vec<String>,
    #[serde(default)]
    pub inherits: Vec<String>,
    #[serde(default)]
    pub renamed_from: Option<String>,
}

/// Spoke 启动时上报给 Hub 的应用授权自声明清单。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppAuthzManifest {
    pub app_slug: String,
    pub build_version: String,
    pub schema_fragment: SchemaFragment,
    pub action_ids: Vec<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub admin_url: Option<String>,
    #[serde(default)]
    pub role_templates: Vec<RoleTemplateManifest>,
}

/// 持久化 [`AppAuthzManifest`] 在 `EntityStore` 中的实体类型名（存放于 `metadata_json`，不参与 Cedar 求值）。
pub const MANIFEST_ENTITY_TYPE: &str = "AppAuthzManifest";

/// Spoke 上报清单的 Hub 确认回执。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterManifestAck {
    pub accepted: bool,
    pub revision: u64,
    /// 接受该清单的 Hub 权威实例标识（Hub 换库重建后会变化，Spoke 据此判定是否需要重注册）。
    #[serde(default)]
    pub authority_id: Option<String>,
}

/// Spoke 拉取增量快照的 RPC 请求体。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullDeltaRequest {
    pub since_revision: u64,
}

/// Hub 下发给 Spoke 的全量或增量同步快照。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthzDeltaSnapshot {
    /// 发布该快照的 Hub 权威实例标识（Hub 首次启动生成并持久化，库重建即变）。
    #[serde(default)]
    pub authority_id: Option<String>,
    pub revision: u64,
    #[serde(default)]
    pub is_full: bool,
    pub entities: Vec<StoredEntity>,
    pub edges: Vec<StoredEdge>,
    pub policies: Vec<StoredPolicy>,
    #[serde(default)]
    pub deleted_entities: Vec<EntityUid>,
    #[serde(default)]
    pub deleted_edges: Vec<(EntityUid, EntityUid)>,
}

impl From<StoreDelta> for AuthzDeltaSnapshot {
    fn from(delta: StoreDelta) -> Self {
        Self {
            authority_id: delta.authority_id,
            revision: delta.revision,
            is_full: delta.is_full,
            entities: delta.entities,
            edges: delta.edges,
            policies: delta.policies,
            deleted_entities: delta.deleted_entities,
            deleted_edges: delta.deleted_edges,
        }
    }
}

impl From<&AuthzDeltaSnapshot> for StoreDelta {
    fn from(delta: &AuthzDeltaSnapshot) -> Self {
        Self {
            authority_id: delta.authority_id.clone(),
            revision: delta.revision,
            is_full: delta.is_full,
            entities: delta.entities.clone(),
            edges: delta.edges.clone(),
            policies: delta.policies.clone(),
            deleted_entities: delta.deleted_entities.clone(),
            deleted_edges: delta.deleted_edges.clone(),
        }
    }
}

/// Hub 广播的版本化失效通知。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthzInvalidationEvent {
    #[serde(default)]
    pub authority_id: Option<String>,
    pub revision: u64,
    pub affected_entities: Vec<EntityUid>,
    pub policy_changed: bool,
}

/// Mesh 同步 RPC 方法名与通知主题常量。
pub const MESH_METHOD_REGISTER_MANIFEST: &str = "auth.sync.register_manifest";
pub const MESH_METHOD_PULL_DELTA: &str = "auth.sync.pull_delta";
pub const MESH_TOPIC_INVALIDATE: &str = "auth.sync.invalidate";
