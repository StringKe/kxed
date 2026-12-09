//! 业务租户的角色名常量（授权裁决由统一 `core::auth::Authorizer` 负责）。

pub const ADMIN: &str = "admin";
pub const MEMBER: &str = "member";
pub const BUSINESS_ROLES: &[&str] = &[ADMIN, MEMBER];

/// 全站用户管理页只给运维租户里的这个角色。
pub const OPERATOR: &str = "operator";
