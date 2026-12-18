use kxed_core::auth::{AuthContext, PrincipalUid};
use kxed_core::{GuardName, Identity};
use kxed_livecell::{Viewer, ViewerProfile, ViewerTenant};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

pub(super) const CLAIMS_VERSION: u8 = 1;

/// 无状态 AEAD 加密 Cookie SSO 票据载荷：子应用验签后无需访问 Hub 数据库即可构建 `Viewer` 与 `ViewerProfile`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatelessSsoClaims {
    pub v: u8,
    pub user_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub issued_at: i64,
    pub exp: i64,
    /// 绝对到期 Unix 秒数（滑动续期不可超过该上限）；旧票据缺省为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abs_exp: Option<i64>,
    /// 最近一次滑动续期时刻（Unix 秒数），保持 `issued_at` 恒为首次签发时刻供吊销水位校验。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renewed_at: Option<i64>,
}

impl StatelessSsoClaims {
    pub fn new(user_id: impl Into<String>, issued_at: i64, exp: i64) -> Self {
        Self {
            v: CLAIMS_VERSION,
            user_id: user_id.into(),
            email: None,
            name: None,
            tenant: None,
            roles: Vec::new(),
            version: None,
            principal_type: None,
            session_id: None,
            issued_at,
            exp,
            abs_exp: None,
            renewed_at: None,
        }
    }

    pub fn with_abs_exp(mut self, abs_exp: i64) -> Self {
        self.abs_exp = Some(abs_exp);
        self
    }

    pub fn with_renewed_at(mut self, renewed_at: i64) -> Self {
        self.renewed_at = Some(renewed_at);
        self
    }

    pub fn with_email(mut self, email: impl Into<String>) -> Self {
        self.email = Some(email.into());
        self
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn with_tenant(mut self, tenant: impl Into<String>) -> Self {
        self.tenant = Some(tenant.into());
        self
    }

    pub fn with_roles(mut self, roles: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.roles = roles.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }

    pub fn with_principal_type(mut self, principal_type: impl Into<String>) -> Self {
        self.principal_type = Some(principal_type.into());
        self
    }

    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = Some(session_id.into());
        self
    }

    pub fn display_name(&self) -> String {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(self.email.as_deref().filter(|s| !s.is_empty()))
            .unwrap_or(self.user_id.as_str())
            .to_owned()
    }

    pub fn to_viewer(&self, guard: &str) -> Viewer {
        self.to_viewer_with_principal_type(guard, None)
    }

    pub fn to_viewer_with_principal_type(
        &self,
        guard: &str,
        principal_type: Option<&str>,
    ) -> Viewer {
        let mut v = Viewer::authenticated(self.user_id.clone())
            .with_guard(guard)
            .with_sso_session_id(self.session_id.as_deref())
            .with_roles(self.roles.iter().cloned());
        let entity_type = principal_type
            .or(self.principal_type.as_deref())
            .unwrap_or(guard);
        if let Ok(uid) = PrincipalUid::new(entity_type, self.user_id.as_str()) {
            v = v.with_principal(uid);
        }
        let mut auth_ctx = AuthContext::new().with_auth_scheme("sso");
        if let Some(t) = self.tenant.as_deref() {
            v = v.with_tenant(t);
            auth_ctx = auth_ctx.with_tenant(t);
        }
        v.with_auth_context(auth_ctx)
    }

    pub fn to_viewer_profile(&self) -> ViewerProfile {
        let menu_tenants = self
            .tenant
            .as_deref()
            .map(|id| vec![ViewerTenant::new(id, id).with_current(true)])
            .unwrap_or_default();
        ViewerProfile {
            display_name: Some(self.display_name()),
            avatar_url: None,
            roles: self.roles.clone(),
            menu_tenants,
        }
    }

    pub(crate) fn to_identity(&self, guard: GuardName) -> Option<Identity> {
        let mut identity = Identity::new(guard, self.user_id.as_str(), "sso").ok()?;
        if let Some(tenant) = self.tenant.as_deref() {
            identity = identity.with_tenant(tenant).ok()?;
        }
        if let Some(version) = self.version.as_deref() {
            identity = identity.with_credential_id(version).ok()?;
        }
        let exp = u64::try_from(self.exp).ok()?;
        identity = identity.with_expires_at(UNIX_EPOCH + Duration::from_secs(exp));
        let mut metadata = Vec::new();
        if let Some(email) = self.email.as_deref().filter(|s| !s.is_empty()) {
            metadata.push(("email", email));
        }
        if let Some(name) = self.name.as_deref().filter(|s| !s.is_empty()) {
            metadata.push(("name", name));
        }
        if let Some(session_id) = self.session_id.as_deref().filter(|s| !s.is_empty()) {
            metadata.push(("sso_session_id", session_id));
        }
        if !metadata.is_empty() {
            identity = identity.with_metadata(metadata).ok()?;
        }
        Some(identity)
    }
}

pub(super) fn claims_from_identity(identity: &Identity) -> StatelessSsoClaims {
    let exp = identity
        .expires_at()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(i64::MAX);
    let mut claims = StatelessSsoClaims::new(identity.subject(), 0, exp);
    if let Some(tenant) = identity.tenant() {
        claims = claims.with_tenant(tenant);
    }
    if let Some(version) = identity.credential_id() {
        claims = claims.with_version(version);
    }
    if let Some(email) = identity.metadata("email") {
        claims = claims.with_email(email);
    }
    if let Some(name) = identity.metadata("name") {
        claims = claims.with_name(name);
    }
    if let Some(session_id) = identity.metadata("sso_session_id") {
        claims = claims.with_session_id(session_id);
    }
    claims
}

/// 无状态 SSO 票据撤销检查钩子：返回 `true` 表示已撤销（拒绝放行），`false` 表示有效。
pub type SsoRevocationCheck =
    Arc<dyn Fn(&StatelessSsoClaims) -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;

#[derive(Clone)]
pub(crate) struct RevocationHook(pub(crate) SsoRevocationCheck);

impl fmt::Debug for RevocationHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<revocation_check>")
    }
}

pub(crate) fn now_unix() -> Option<i64> {
    i64::try_from(
        kxed_core::clock::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_secs(),
    )
    .ok()
}

pub(super) fn extract_cookie(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(axum::http::header::COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|text| text.split(';'))
        .filter_map(|pair| tower_cookies::Cookie::parse_encoded(pair.trim().to_owned()).ok())
        .find(|cookie| cookie.name() == name)
        .map(|cookie| cookie.value().to_owned())
}
