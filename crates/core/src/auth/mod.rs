//! kxed 唯一身份与授权契约层（不依赖 `cedar-policy` 具体实现）。
//! 定义主体/资源/动作标识、[`AuthContext`]、[`Authorizer`]、[`FilterPlan`]、[`SchemaRegistry`] 与 [`RouteAuthDecl`]。

mod authorizer;
mod batch;
mod context;
mod entity;
mod filter;
mod handle;
mod revalidation;
mod schema;
mod system_call;
#[cfg(test)]
mod tests;

pub use authorizer::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterRequest,
};
pub use batch::{BatchAuthzRequest, BatchResource};
pub use context::{AuthContext, RecentAuth};
pub use entity::{
    is_valid_entity_type, AccessPrincipal, AccessResource, ActionMeta, ActionSet, AttrValue,
    ColumnMapping, EntityUid, PrincipalUid, MAX_ENTITY_ID_BYTES, MAX_ENTITY_TYPE_BYTES,
};
pub use filter::{CompiledFilter, FilterExpr, FilterOp, FilterPlan};
pub use handle::AuthHandle;
pub use revalidation::{IdentityRevalidation, Initiator};
pub use schema::{
    ActionSchema, AttrSchema, AttrType, EntityTypeSchema, RouteAuthDecl, SchemaFragment,
    SchemaRegistry,
};
pub use system_call::{SystemCall, MAX_SYSTEM_CALL_NAME_BYTES, MAX_SYSTEM_CALL_REASON_BYTES};
