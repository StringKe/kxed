//! `plugins::auth::engine`：单机原生 Cedar 授权引擎、TPE 列表过滤器、统一 `EntityStore` 与全量审计。

pub mod audit;
pub mod authorizer;
pub mod builtin_policies;
pub mod filter;
pub mod schema;
pub mod store;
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

pub use audit::{AuthzAuditSink, MemoryAuthzAuditSink, TracingAuthzAuditSink};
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
    now_utc_us, EntityStatus, EntityStore, MemoryEntityStore, StoredEdge, StoredEntity,
    StoredPolicy,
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
    SqlEntityStore, AUTH_EDGES_TABLE, AUTH_ENTITIES_TABLE, AUTH_POLICIES_TABLE,
};

pub use cedar_policy;
