//! 调用方来源、凭据解析、入口门禁、近期认证与跨进程委托授权。

pub(crate) mod caller;
mod decl;
pub(crate) mod delegate;
pub(crate) mod gate;
pub(crate) mod recent_auth;
mod resolution;

pub use caller::{CallMeta, Caller, Credential, Origin};
pub use decl::ProcedureAuthRegistry;
pub use delegate::{
    admit_delegated, delegate, idempotency_key, precheck_bound, retry_idempotent, DelegatedCaller,
    DelegatedScope, DelegationLifetimes,
};
pub use gate::ProcedureAuthorizer;
pub use recent_auth::{verify_recent_auth, RecentAuthVerifier, CONFIRMATION_HEADER};
pub use resolution::{BearerResolution, IdentityResolution};
