//! 统一身份跨插件适配器：有状态会话校验、Mesh PAT、MCP、JSON-RPC、OIDC、Cedar 与 Fly 后台适配。

pub mod auth_pat;
pub mod cedar;
#[cfg(feature = "livecell-fly")]
pub mod fly;
#[cfg(feature = "livecell-fly")]
mod fly_admin;
#[cfg(feature = "livecell-fly")]
mod fly_admin_tenancy;
#[cfg(feature = "livecell-fly")]
mod fly_factors;
#[cfg(feature = "livecell-fly")]
mod fly_tokens;
#[cfg(feature = "auth-oauth-provider")]
pub mod oidc;
#[cfg(test)]
mod tests;

pub use auth_pat::IdentityAuthValidator;
#[cfg(feature = "auth-sync")]
pub use auth_pat::IdentityHubPatVerifier;
#[cfg(feature = "rpc-jsonrpc")]
pub use auth_pat::IdentityJsonRpcAuthenticator;
#[cfg(feature = "rpc-mcp")]
pub use auth_pat::IdentityMcpAuthenticator;
pub use cedar::{CedarIdentitySubscriber, CedarPrincipalChange};
#[cfg(feature = "livecell-fly")]
pub use fly::FlyIdentityAdapter;
#[cfg(feature = "livecell-fly")]
pub use fly_tokens::IdentityApiTokenService;
#[cfg(feature = "auth-oauth-provider")]
pub use oidc::{IdentityOAuthSubjectSource, IdentityOidcSubjects};
