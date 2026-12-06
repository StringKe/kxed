//! 基于 `MeshPlugin` 的多 kxed 应用 Hub-Spoke 跨应用统一身份与标准 RBAC 权限体系（`mesh-iam`）。

pub mod ctx;
pub mod error;
#[cfg(feature = "livecell-fly")]
#[cfg_attr(docsrs, doc(cfg(all(feature = "mesh-iam", feature = "livecell-fly"))))]
pub mod fly;
pub mod hub;
mod hub_broadcast;
pub(crate) mod hub_mount;
pub mod policy;
#[cfg(test)]
mod policy_tests;
mod role_types;
pub mod spoke;
pub mod store;
#[cfg(test)]
mod tests;
pub mod types;

use std::time::Duration;

/// 子站向总台注册应用清单的内部 Mesh RPC 方法名。
pub const RPC_REGISTER_APP: &str = "iam.register_app";
/// 子站向总台解析主体访问权限的内部 Mesh RPC 方法名。
pub const RPC_RESOLVE_ACCESS: &str = "iam.resolve_access";
/// 查询总台全部已注册应用的内部 Mesh RPC 方法名。
pub const RPC_LIST_APPS: &str = "iam.list_apps";
/// 总台向在线子站扇出缓存失效通知的 Mesh Notify 主题名。
pub const TOPIC_INVALIDATE: &str = "iam.invalidate";
/// 子站本地权限缓存默认 TTL（60 秒）。
pub const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(60);
/// 子站本地权限缓存默认最大条目数（10,000）。
pub const DEFAULT_MAX_CACHE_ENTRIES: u64 = 10_000;

pub use crate::mesh::config::MeshIamConfig;
pub use ctx::AppCtxMeshIam;
pub use error::IamError;
#[cfg(feature = "livecell-fly")]
#[cfg_attr(docsrs, doc(cfg(all(feature = "mesh-iam", feature = "livecell-fly"))))]
pub use fly::{
    BroadcastCheck, IamAppsResource, IamRolesResource, IamUserOption, IamUserRolesResource,
};
pub use hub::MeshIamHub;
pub use policy::{QuadAction, QuadPolicy};
pub use spoke::MeshIamSpoke;
#[cfg(feature = "mesh-iam-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam-sql")))]
pub use store::{
    iam_migrations, SqlIamStore, IAM_APPS_TABLE, IAM_ROLES_TABLE, IAM_USER_ROLES_TABLE,
};
pub use store::{IamStore, MemoryIamStore, RoleFilter, RolePage, UserRoleFilter, UserRolePage};
#[cfg(feature = "mesh-iam-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam-redis")))]
pub use store::{RedisIamStore, DEFAULT_REDIS_PREFIX};
pub use types::{
    is_app_permission, matches_permission, AccessibleApp, AppManifest, DeletedRole,
    IamInvalidation, IamRole, PermissionSpec, ResolvedAccess, UserRoleAssignment, UserRoleBinding,
    DEFAULT_TENANT_ID, WILDCARD_APP_SLUG,
};
