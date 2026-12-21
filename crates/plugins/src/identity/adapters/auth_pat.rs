//! 有状态会话校验器、Mesh 远程 PAT 验签器、受限 MCP 与 JSON-RPC 统一身份适配器。

use crate::auth::{AuthError, AuthSessionValidator, StoredAuthSession};
use crate::identity::compat::{is_constant_time_str_eq, UtcTimestamp};
#[cfg(any(feature = "auth-sync", feature = "rpc-mcp"))]
use crate::identity::error::IdentityError;
use crate::identity::service::IdentityHandle;

/// 实现 [`AuthSessionValidator`]，实时核验四表主体活性、撤销水位、`security_stamp` 与模拟操作人活性。
#[derive(Clone)]
pub struct IdentityAuthValidator {
    handle: IdentityHandle,
    expected_realm: Option<String>,
}

impl IdentityAuthValidator {
    pub fn new(handle: IdentityHandle) -> Self {
        Self {
            handle,
            expected_realm: None,
        }
    }

    #[must_use]
    pub fn with_realm(mut self, realm_id: impl Into<String>) -> Self {
        self.expected_realm = Some(realm_id.into());
        self
    }

    async fn is_user_entry_valid(
        &self,
        subject: &str,
        stamp: Option<&str>,
        created_at_secs: i64,
    ) -> Result<bool, AuthError> {
        let Ok(user_id) = subject.trim().parse::<i64>() else {
            return Ok(false);
        };
        let user = match self.handle.store().find_user_by_id(user_id).await {
            Ok(Some(user)) => user,
            Ok(None) => return Ok(false),
            Err(err) if err.is_unavailable() => return Err(AuthError::Unavailable),
            Err(_) => return Ok(false),
        };
        if !user.is_operable() {
            return Ok(false);
        }
        if self
            .expected_realm
            .as_deref()
            .is_some_and(|r| user.realm_id != r)
        {
            return Ok(false);
        }
        if let Some(expected_stamp) = stamp {
            if !is_constant_time_str_eq(&user.security_stamp, expected_stamp) {
                return Ok(false);
            }
        }
        let created_ts = UtcTimestamp::from_unix_secs(created_at_secs);
        if user.revoked_before_at.is_some_and(|w| created_ts <= w) {
            return Ok(false);
        }
        Ok(true)
    }
}

impl AuthSessionValidator for IdentityAuthValidator {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        let subject_ok = self
            .is_user_entry_valid(
                &session.principal.subject,
                session.principal.security_stamp.as_deref(),
                session.info.created_at,
            )
            .await?;
        if !subject_ok {
            return Ok(false);
        }
        if let Some(operator) = session.principal.impersonator() {
            let imp_ok = self
                .is_user_entry_valid(
                    &operator.subject,
                    operator.security_stamp.as_deref(),
                    session.info.created_at,
                )
                .await?;
            if !imp_ok {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// 基于统一身份内核 API Key 的 Hub 远程 PAT 验签器（供 `AuthSyncHub` 处理 `auth.sync.verify_pat`）。
#[cfg(feature = "auth-sync")]
#[derive(Clone)]
pub struct IdentityHubPatVerifier {
    handle: IdentityHandle,
    guard: String,
}

#[cfg(feature = "auth-sync")]
impl IdentityHubPatVerifier {
    pub fn new(handle: IdentityHandle, guard: impl Into<String>) -> Self {
        Self {
            handle,
            guard: guard.into(),
        }
    }
}

#[cfg(feature = "auth-sync")]
impl crate::auth::sync::HubPatVerifier for IdentityHubPatVerifier {
    fn verify<'a>(
        &'a self,
        peer_slug: &'a str,
        raw_token: &'a str,
    ) -> kxed_core::auth::BoxFuture<
        'a,
        Result<crate::auth::sync::VerifyPatResponse, kxed_core::AppErr>,
    > {
        Box::pin(async move {
            if peer_slug.trim().is_empty() {
                return Err(kxed_core::AppErr::forbidden().with_code("mesh_peer_forbidden"));
            }
            let token = raw_token.trim();
            if token.is_empty() {
                return Err(kxed_core::AppErr::unauthorized());
            }
            let verified = match self.handle.verify_api_key(token, None).await {
                Ok(v) => v,
                Err(err) if err.is_unavailable() => {
                    return Err(kxed_core::AppErr::authentication_unavailable());
                }
                Err(IdentityError::TenantSuspended | IdentityError::Forbidden(_)) => {
                    return Err(kxed_core::AppErr::forbidden());
                }
                Err(_) => return Err(kxed_core::AppErr::unauthorized()),
            };
            Ok(crate::auth::sync::VerifyPatResponse {
                subject: verified.user.id.to_string(),
                credential_id: verified.credential.id.to_string(),
                guard: self.guard.clone(),
                abilities: verified.abilities,
                tenant: verified.tenant_id,
                expires_at: verified
                    .credential
                    .expires_at
                    .map(|t| t.as_unix_secs())
                    .unwrap_or(0),
            })
        })
    }
}

/// 受限 MCP 只读工具 PAT 认证器，将统一身份 API Key 映射为 [`RestrictedMcpIdentity`]。
#[cfg(feature = "rpc-mcp")]
#[derive(Clone)]
pub struct IdentityMcpAuthenticator {
    handle: IdentityHandle,
    principal_type: String,
}

#[cfg(feature = "rpc-mcp")]
impl IdentityMcpAuthenticator {
    pub fn new(handle: IdentityHandle) -> Self {
        Self {
            handle,
            principal_type: "User".to_owned(),
        }
    }

    #[must_use]
    pub fn with_principal_type(mut self, entity_type: impl Into<String>) -> Self {
        self.principal_type = entity_type.into();
        self
    }
}

#[cfg(feature = "rpc-mcp")]
impl crate::rpc::mcp::RestrictedMcpAuthenticator for IdentityMcpAuthenticator {
    fn authenticate<'a>(
        &'a self,
        _ctx: &'a kxed_core::AppCtx,
        token: &'a str,
        request: &'a crate::rpc::mcp::RestrictedMcpRequest,
    ) -> kxed_core::auth::BoxFuture<
        'a,
        Result<crate::rpc::mcp::RestrictedMcpIdentity, crate::rpc::mcp::RestrictedMcpAuthError>,
    > {
        use crate::rpc::mcp::{RestrictedMcpAuthError, RestrictedMcpIdentity};
        Box::pin(async move {
            let verified = match self.handle.verify_api_key(token, request.client_ip).await {
                Ok(v) => v,
                Err(err) if err.is_unavailable() => {
                    return Err(RestrictedMcpAuthError::Unavailable);
                }
                Err(IdentityError::Forbidden(_) | IdentityError::TenantSuspended) => {
                    return Err(RestrictedMcpAuthError::Forbidden);
                }
                Err(_) => return Err(RestrictedMcpAuthError::Unauthenticated),
            };
            let principal = kxed_core::auth::PrincipalUid::new(
                self.principal_type.as_str(),
                verified.user.id.to_string(),
            )
            .map_err(|_| RestrictedMcpAuthError::Unauthenticated)?;
            let mut ident =
                RestrictedMcpIdentity::new(principal, verified.credential.id.to_string())
                    .with_scopes(verified.abilities)
                    .with_metadata("realm_id", verified.user.realm_id)
                    .with_metadata("public_id", verified.user.public_id)
                    .with_metadata("kind", verified.user.kind.as_str())
                    .with_metadata("on_behalf_of_allowed", verified.on_behalf_of_allowed);
            if let Some(tid) = verified.tenant_id {
                ident = ident.with_tenant(tid);
            }
            Ok(ident)
        })
    }
}

/// JSON-RPC 2.0 灵活模式身份鉴权器：支持 Bearer API Key 与会话令牌，存储故障严格 fail-closed 503。
#[cfg(feature = "rpc-jsonrpc")]
#[derive(Clone)]
pub struct IdentityJsonRpcAuthenticator {
    handle: IdentityHandle,
    expected_realm: Option<String>,
}

#[cfg(feature = "rpc-jsonrpc")]
impl IdentityJsonRpcAuthenticator {
    pub fn new(handle: IdentityHandle) -> Self {
        Self {
            handle,
            expected_realm: None,
        }
    }

    #[must_use]
    pub fn with_realm(mut self, realm_id: impl Into<String>) -> Self {
        self.expected_realm = Some(realm_id.into());
        self
    }
}

#[cfg(feature = "rpc-jsonrpc")]
impl crate::rpc::jsonrpc::JsonRpcAuthenticator for IdentityJsonRpcAuthenticator {
    fn authenticate<'a>(
        &'a self,
        ctx: &'a kxed_core::AppCtx,
        headers: &'a axum::http::HeaderMap,
    ) -> crate::rpc::jsonrpc::JsonRpcFuture<
        'a,
        Result<crate::rpc::jsonrpc::JsonRpcCaller, crate::rpc::jsonrpc::JsonRpcAuthFailure>,
    > {
        use crate::identity::middleware::extract_bearer_strict;
        use crate::rpc::jsonrpc::{JsonRpcAuthFailure, JsonRpcCaller};
        Box::pin(async move {
            let token = match extract_bearer_strict(headers) {
                Ok(Some(tok)) => tok,
                Ok(None) => {
                    return Err(JsonRpcAuthFailure::http(kxed_core::AppErr::unauthorized()))
                }
                Err(err) => return Err(JsonRpcAuthFailure::http(kxed_core::AppErr::from(err))),
            };
            let prefix = &self.handle.policy().credentials.api_key.token_prefix;
            if !prefix.is_empty() && token.starts_with(prefix) {
                let verified = self
                    .handle
                    .verify_api_key(&token, ctx.client_ip())
                    .await
                    .map_err(|err| JsonRpcAuthFailure::http(kxed_core::AppErr::from(err)))?;
                if self
                    .expected_realm
                    .as_deref()
                    .is_some_and(|r| verified.user.realm_id != r)
                {
                    return Err(JsonRpcAuthFailure::http(kxed_core::AppErr::unauthorized()));
                }
                let meta = serde_json::json!({
                    "realm_id": verified.user.realm_id,
                    "public_id": verified.user.public_id,
                    "kind": verified.user.kind.as_str(),
                    "tenant_id": verified.tenant_id,
                    "credential_id": verified.credential.id.to_string(),
                });
                return Ok(JsonRpcCaller::new(verified.user.id.to_string())
                    .with_scopes(verified.abilities)
                    .with_metadata(meta));
            }
            let ip_str = ctx.client_ip().map(|ip| ip.to_string());
            let pair = self
                .handle
                .authenticate_session(
                    &token,
                    self.expected_realm.as_deref(),
                    headers.get("x-device-id").and_then(|v| v.to_str().ok()),
                    ip_str.as_deref(),
                )
                .await
                .map_err(|err| JsonRpcAuthFailure::http(kxed_core::AppErr::from(err)))?;
            let meta = serde_json::json!({
                "realm_id": pair.user.realm_id,
                "public_id": pair.user.public_id,
                "kind": pair.user.kind.as_str(),
                "tenant_id": pair.session.tenant_id,
                "session_id": pair.session.id.to_string(),
            });
            Ok(JsonRpcCaller::new(pair.user.id.to_string()).with_metadata(meta))
        })
    }
}
