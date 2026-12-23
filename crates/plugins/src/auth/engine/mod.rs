//! `plugins::auth::engine`：单机原生 Cedar 授权引擎、TPE 列表过滤器、统一 `EntityStore` 与全量审计。

pub mod ability_map;
pub mod audit;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
)]
pub mod audit_sql;
pub mod authorizer;
pub mod builtin_policies;
pub(crate) mod closure_cache;
pub mod filter;
pub mod schema;
pub(crate) mod schema_projection;
pub mod store;
#[cfg(test)]
mod store_authority;
#[cfg(test)]
mod store_contract;
#[cfg(any(feature = "auth-redis", feature = "seaorm"))]
mod store_methods;
#[cfg(feature = "auth-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-redis")))]
pub mod store_redis;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
)]
pub mod store_sql;

#[cfg(test)]
mod tests;
#[cfg(all(test, feature = "seaorm-mysql"))]
mod tests_tidb;

pub use ability_map::TokenAbilityMap;
pub use audit::{AuthzAuditSink, MemoryAuthzAuditSink, TracingAuthzAuditSink};
#[cfg(all(
    any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")),
    feature = "seaorm-migration"
))]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use audit_sql::authz_audit_migrations;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
)]
pub use audit_sql::{AuthzAuditRow, SqlAuthzAuditSink, AUTHZ_AUDIT_LOG_TABLE};
pub(crate) use authorizer::offload;
pub use authorizer::CedarAuthorizer;
pub use builtin_policies::{
    builtin_guardrail_policies, AUTH_ACTION_CHANGE_PASSWORD, AUTH_ACTION_DELETE_ACCOUNT,
    AUTH_ACTION_MANAGE_TWO_FACTOR, BUILTIN_FORBID_IMPERSONATOR_SENSITIVE_ID,
    BUILTIN_FORBID_RESTRICTED_TOKEN_ID,
};
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"), test))]
pub use filter::{filter_plan_to_sea_query, SqlFilterPlan};
pub use schema::{build_cedar_schema, build_cedar_schema_json};
pub use store::{
    now_utc_us, EntityStatus, EntityStore, MemoryEntityStore, StoreDelta, StoredEdge, StoredEntity,
    StoredManifest, StoredPolicy, StoredPolicyTemplate, StoredTemplateLink,
};
#[cfg(feature = "auth-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth-redis")))]
pub use store_redis::RedisEntityStore;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
)]
pub use store_sql::{
    AuthzTables, SqlEntityStore, AUTH_EDGES_TABLE, AUTH_ENTITIES_TABLE, AUTH_MANIFESTS_TABLE,
    AUTH_POLICIES_TABLE, AUTH_POLICY_TEMPLATES_TABLE, AUTH_TEMPLATE_LINKS_TABLE,
};

pub use cedar_policy;
