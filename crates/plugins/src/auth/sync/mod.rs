//! `plugins::auth::sync`：可选 Mesh 分布式同步适配器（仅在启用 Mesh 时激活）。
//! 负责 Spoke 清单上报、Hub 增量快照下发及授权变更版本化失效广播。

mod hub;
#[cfg(feature = "mesh")]
mod hub_mesh;
mod materialize;
mod pat;
mod spoke;
mod spoke_manifest;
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
    AuthSessionsPatVerifier, HubPatVerifier, MESH_METHOD_VERIFY_PAT, SubjectActiveCheck,
    VerifyPatRequest, VerifyPatResponse, parse_bearer_header,
};
pub use spoke::AuthSyncSpoke;

use crate::auth::engine::{
    StoreDelta, StoredEdge, StoredEntity, StoredPolicy, StoredPolicyTemplate, StoredTemplateLink,
};
use kxed_core::auth::{EntityUid, SchemaFragment};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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
    /// Spoke 与 Hub 核对授权版本的间隔（秒，默认 30）；漏收失效广播时靠它追上。
    #[serde(default = "default_reconcile_interval_secs")]
    pub reconcile_interval_secs: u64,
    /// Spoke 清单尚未被 Hub 接受前是否将插件就绪状态保持为 `not_ready`（默认 `false`）。
    #[serde(default)]
    pub require_manifest_registered: bool,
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
    /// 可选作用域实体类型（如 `"Site"` / `"Tenant"`）；声明后与职责模板解耦，不按资源实例展开角色。
    #[serde(default)]
    pub scope_type: Option<String>,
    /// 可选 Cedar Policy Template 源码（含 `?principal` / `?resource` 槽位），由 Hub 物化并同步给对应 Spoke。
    #[serde(default)]
    pub policy_template: Option<String>,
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

impl AppAuthzManifest {
    /// 计算清单内容的确定性 SHA-256 摘要（`sha256:<64-hex>`），用于端到端对账与幂等校验。
    pub fn digest(&self) -> String {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        format!("sha256:{}", const_hex::encode(Sha256::digest(&bytes)))
    }
}

/// 应用授权清单审计与逻辑实体类型名（清单正文已独立存放于专用清单存储，不混入 `kxed_auth_entities`）。
pub const MANIFEST_ENTITY_TYPE: &str = "AppAuthzManifest";

/// 流式注册单份清单允许的最大 JSON 字节数上限（8 MiB）。
pub const MAX_MANIFEST_BYTES: usize = 8 * 1024 * 1024;

/// Spoke 打开流式清单注册 RPC 的首帧握手元信息。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterManifestOpen {
    pub app_slug: String,
    pub build_version: String,
    #[serde(default)]
    pub digest: String,
}

/// Spoke 上报清单的 Hub 确认回执。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterManifestAck {
    pub accepted: bool,
    pub revision: u64,
    /// 接受该清单的 Hub 权威实例标识（Hub 换库重建后会变化，Spoke 据此判定是否需要重注册）。
    #[serde(default)]
    pub authority_id: Option<String>,
    /// Hub 实际落库确认的清单内容摘要（与 [`AppAuthzManifest::digest`] 一致）。
    #[serde(default)]
    pub manifest_digest: Option<String>,
}

/// 查询 Hub 上指定应用清单注册状态的 RPC 请求体。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestStatusRequest {
    pub app_slug: String,
}

/// Hub 返回的应用清单注册状态摘要（用于对账与排障，不回传大清单正文）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestStatusResponse {
    pub app_slug: String,
    pub registered: bool,
    #[serde(default)]
    pub build_version: Option<String>,
    #[serde(default)]
    pub digest: Option<String>,
    #[serde(default)]
    pub revision: Option<u64>,
    #[serde(default)]
    pub updated_at: Option<i64>,
    #[serde(default)]
    pub authority_id: Option<String>,
}

/// Spoke 本地观测到的清单注册状态快照（包含本地摘要、已确认摘要与连续失败诊断）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpokeManifestStatus {
    pub app_slug: String,
    pub build_version: String,
    pub local_digest: String,
    pub registered: bool,
    #[serde(default)]
    pub accepted_digest: Option<String>,
    #[serde(default)]
    pub authority_id: Option<String>,
    pub consecutive_failures: u32,
    #[serde(default)]
    pub last_error: Option<String>,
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
    pub policy_templates: Vec<StoredPolicyTemplate>,
    #[serde(default)]
    pub template_links: Vec<StoredTemplateLink>,
    #[serde(default)]
    pub deleted_entities: Vec<EntityUid>,
    #[serde(default)]
    pub deleted_edges: Vec<(EntityUid, EntityUid)>,
    #[serde(default)]
    pub deleted_policy_templates: Vec<String>,
    #[serde(default)]
    pub deleted_template_links: Vec<String>,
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
            policy_templates: delta.policy_templates,
            template_links: delta.template_links,
            deleted_entities: delta.deleted_entities,
            deleted_edges: delta.deleted_edges,
            deleted_policy_templates: delta.deleted_policy_templates,
            deleted_template_links: delta.deleted_template_links,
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
            policy_templates: delta.policy_templates.clone(),
            template_links: delta.template_links.clone(),
            deleted_entities: delta.deleted_entities.clone(),
            deleted_edges: delta.deleted_edges.clone(),
            deleted_policy_templates: delta.deleted_policy_templates.clone(),
            deleted_template_links: delta.deleted_template_links.clone(),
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

/// 授权失效广播的单目标失败记录（整服务离线/全排水时 `instance_id` 为 `None`，单副本失败时为 `Some(instance_id)`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthzInvalidationFailure {
    pub peer: String,
    #[serde(default)]
    pub instance_id: Option<String>,
    pub error: String,
}

/// [`AuthSyncHub::broadcast_invalidation`] 的多副本并发扇出汇总报告。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthzInvalidationReport {
    pub total_instances: usize,
    pub delivered_instances: usize,
    pub skipped_draining: usize,
    pub delivered_peers: usize,
    pub failed: Vec<AuthzInvalidationFailure>,
}

impl AuthzInvalidationReport {
    /// 是否全部目标实例均已送达确认且无离线/失败记录。
    pub fn is_all_delivered(&self) -> bool {
        self.delivered_instances == self.total_instances && self.failed.is_empty()
    }

    /// 是否存在离线对端或投递失败的实例。
    pub fn has_failures(&self) -> bool {
        !self.failed.is_empty()
    }
}

/// Mesh 同步 RPC 方法名与通知主题常量。
pub const MESH_METHOD_REGISTER_MANIFEST: &str = "auth.sync.register_manifest";
pub const MESH_METHOD_MANIFEST_STATUS: &str = "auth.sync.manifest_status";
pub const MESH_METHOD_PULL_DELTA: &str = "auth.sync.pull_delta";
pub const MESH_TOPIC_INVALIDATE: &str = "auth.sync.invalidate";
