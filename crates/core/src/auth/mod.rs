//! kxed 唯一身份与授权契约层（不依赖 `cedar-policy` 具体实现）。
//!
//! 定义强类型主体/资源/动作标识、[`AuthContext`]、唯一授权与过滤契约 [`Authorizer`]、
//! 轻量过滤 AST [`FilterPlan`]/[`FilterExpr`]、Schema 中间表示 [`SchemaRegistry`] 与路由强制声明 [`RouteAuthDecl`]。

mod authorizer;
mod context;
mod entity;
mod filter;
mod handle;
mod revalidation;
mod schema;
#[cfg(test)]
mod tests;

pub use authorizer::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterRequest,
};
pub use context::{AuthContext, RecentAuth};
pub use entity::{
    is_valid_entity_type, AccessPrincipal, AccessResource, ActionMeta, ActionSet, AttrValue,
    ColumnMapping, EntityUid, PrincipalUid, SystemCall, MAX_ENTITY_ID_BYTES, MAX_ENTITY_TYPE_BYTES,
    MAX_SYSTEM_CALL_NAME_BYTES, MAX_SYSTEM_CALL_REASON_BYTES,
};
pub use filter::{FilterExpr, FilterOp, FilterPlan};
pub use handle::AuthHandle;
pub use revalidation::{IdentityRevalidation, Initiator};
pub use schema::{
    ActionSchema, AttrSchema, AttrType, EntityTypeSchema, RouteAuthDecl, SchemaFragment,
    SchemaRegistry,
};
