use crate::auth::{AuthError, AuthKind, AuthSessions};
use kxed_core::AppErr;
use kxed_core::auth::{AuthContext, AuthzError, BoxFuture};
use kxed_core::http::header::AUTHORIZATION;
use kxed_core::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;

/// Spoke 经 Mesh 向 Hub 远程验签个人 API 令牌（PAT）的 RPC 方法名。
pub const MESH_METHOD_VERIFY_PAT: &str = "auth.sync.verify_pat";

/// 远程验签 PAT 的 Mesh RPC 请求体（`Debug` 脱敏，严禁打印明文令牌）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyPatRequest {
    pub token: String,
}

impl fmt::Debug for VerifyPatRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifyPatRequest")
            .field("token", &"[REDACTED]")
            .finish()
    }
}

/// 远程验签 PAT 成功后由 Hub 返回的主体与能力摘要。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyPatResponse {
    pub subject: String,
    pub credential_id: String,
    pub guard: String,
    pub abilities: Vec<String>,
    pub tenant: Option<String>,
    pub expires_at: i64,
}

impl VerifyPatResponse {
    /// 校验令牌是否拥有指定粗粒度能力码（空能力码必返回 `false`，支持 `"*"` 通配）。
    pub fn has_ability(&self, required: &str) -> bool {
        let required = required.trim();
        if required.is_empty() {
            return false;
        }
        self.abilities
            .iter()
            .any(|value| value == "*" || value == required)
    }

    /// 构造带 `is_restricted_token = true` 与原始 `abilities` 的 [`AuthContext`]，
    /// 配合 [`crate::auth::TokenAbilityMap`] 直接交由 `CedarAuthorizer` 求值，无需业务层手工覆写 `action_id`。
    pub fn to_auth_context(&self) -> AuthContext {
        let mut ctx = AuthContext::new().with_restricted_token(self.abilities.iter().cloned());
        if let Some(ref tenant) = self.tenant {
            ctx = ctx.with_tenant(tenant.clone());
        }
        ctx
    }
}

/// 严格解析 `Authorization: Bearer <token>` 头：
/// - 无 `Authorization` 头或非 `Bearer ` 前缀返回 `None`（允许走其他认证方式）；
/// - 显式携带 `Bearer` 但令牌为空或含空白返回 `Some(Err(401))`，调用方**严禁回退 Cookie/SSO**。
pub fn parse_bearer_header(headers: &HeaderMap) -> Option<Result<&str, AppErr>> {
    let raw = headers.get(AUTHORIZATION)?;
    let Ok(text) = raw.to_str() else {
        return Some(Err(AppErr::unauthorized()));
    };
    let trimmed = text.trim();
    if trimmed.len() < 6 || !trimmed[..6].eq_ignore_ascii_case("bearer") {
        return None;
    }
    let rest = &trimmed[6..];
    if rest.is_empty() {
        return Some(Err(AppErr::unauthorized()));
    }
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let token = rest.trim();
    if token.is_empty() || token.chars().any(char::is_whitespace) {
        return Some(Err(AppErr::unauthorized()));
    }
    Some(Ok(token))
}

/// Hub 侧远程 PAT 验签器扩展点（供 `AuthSyncHub` 处理 `auth.sync.verify_pat`）。
pub trait HubPatVerifier: Send + Sync + 'static {
    fn verify<'a>(
        &'a self,
        peer_slug: &'a str,
        raw_token: &'a str,
    ) -> BoxFuture<'a, Result<VerifyPatResponse, AppErr>>;
}

/// 主体活性异步检查回调（用于拦截已离职/停用员工的存量 PAT）。
pub type SubjectActiveCheck =
    Arc<dyn Fn(String) -> BoxFuture<'static, Result<bool, AuthzError>> + Send + Sync>;

/// 内置基于 [`AuthSessions`] 的 Hub PAT 验签器：强制校验 `AuthKind::Token`、可选主体活性，所有存储故障 fail-closed 返 503。
pub struct AuthSessionsPatVerifier {
    sessions: Arc<AuthSessions>,
    subject_active_check: Option<SubjectActiveCheck>,
}

impl AuthSessionsPatVerifier {
    pub fn new(sessions: Arc<AuthSessions>) -> Self {
        Self {
            sessions,
            subject_active_check: None,
        }
    }

    /// 绑定额外的主体活性校验器（如校验 Cedar `Employee::<subject>.active == true`）。
    #[must_use]
    pub fn with_subject_active_check(mut self, check: SubjectActiveCheck) -> Self {
        self.subject_active_check = Some(check);
        self
    }
}

impl HubPatVerifier for AuthSessionsPatVerifier {
    fn verify<'a>(
        &'a self,
        peer_slug: &'a str,
        raw_token: &'a str,
    ) -> BoxFuture<'a, Result<VerifyPatResponse, AppErr>> {
        Box::pin(async move {
            if peer_slug.trim().is_empty() {
                return Err(AppErr::forbidden().with_code("mesh_peer_forbidden"));
            }
            let token = raw_token.trim();
            if token.is_empty() {
                return Err(AppErr::unauthorized());
            }
            let identity = match self.sessions.authenticate_token(token).await {
                Ok(identity) => identity,
                Err(AuthError::Unavailable) => {
                    return Err(AppErr::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "authentication store unavailable during PAT verification",
                    )
                    .with_code("auth_unavailable"));
                }
                Err(_) => return Err(AppErr::unauthorized()),
            };
            let Some(session_id) = identity.auth_session() else {
                return Err(AppErr::unauthorized());
            };
            let info = match self.sessions.session(session_id).await {
                Ok(Some(info)) if info.kind == AuthKind::Token => info,
                Ok(_) => return Err(AppErr::unauthorized()),
                Err(AuthError::Unavailable) => {
                    return Err(AppErr::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "authentication store unavailable during PAT session lookup",
                    )
                    .with_code("auth_unavailable"));
                }
                Err(_) => return Err(AppErr::unauthorized()),
            };
            if let Some(ref check) = self.subject_active_check {
                match check(info.subject.clone()).await {
                    Ok(true) => {}
                    Ok(false) => return Err(AppErr::unauthorized()),
                    Err(_) => {
                        return Err(AppErr::new(
                            StatusCode::SERVICE_UNAVAILABLE,
                            "subject status store unavailable during PAT verification",
                        )
                        .with_code("authorization_unavailable"));
                    }
                }
            }
            Ok(VerifyPatResponse {
                subject: info.subject,
                credential_id: info.id,
                guard: info.guard.as_str().to_owned(),
                abilities: info.abilities,
                tenant: info.tenant,
                expires_at: info.expires_at,
            })
        })
    }
}

/// 将 Mesh 远程 PAT 验签错误映射为严格 fail-closed HTTP 错误（仅 401/403 透传，其余一律 503）。
#[cfg(feature = "mesh")]
pub fn map_mesh_pat_error(err: crate::mesh::MeshError) -> AppErr {
    match err {
        crate::mesh::MeshError::Remote { status: 401, .. } => AppErr::unauthorized(),
        crate::mesh::MeshError::Remote { status: 403, .. }
        | crate::mesh::MeshError::PeerNotAllowed { .. } => AppErr::forbidden(),
        other => {
            tracing::warn!(
                target: "kxed::auth::sync",
                error = %other,
                "remote PAT verification via mesh failed closed"
            );
            AppErr::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "remote PAT verification unavailable",
            )
            .with_code("auth_unavailable")
        }
    }
}
