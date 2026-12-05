use super::sso::FlySsoConfig;
use crate::auth::StatelessCookieVerifier;
use axum::http::header::COOKIE;
use axum::http::{HeaderMap, HeaderValue};
use kxed_core::crypto::{AppKey, Crypto};
use kxed_core::{ExposeSecret, GuardName, Identity};
use kxed_livecell::{Viewer, ViewerGrants, ViewerProfile, ViewerTenant};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::{Duration, UNIX_EPOCH};
use tower_cookies::cookie::SameSite;
use tower_cookies::Cookie;

const CLAIMS_VERSION: u8 = 1;
const PURPOSE_PREFIX: &str = "kxed fly stateless sso v1:";
const MAX_COOKIE_VALUE_BYTES: usize = 3_800;
const MAX_CACHED_CLAIMS: usize = 4_096;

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
    pub issued_at: i64,
    pub exp: i64,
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
            issued_at,
            exp,
        }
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
        let v = Viewer::authenticated(self.user_id.clone()).with_guard(guard);
        let v = match self.tenant.as_deref() { Some(t) => v.with_tenant(t), None => v };
        if self.roles.is_empty() { v } else { v.with_grants(ViewerGrants::new().with_roles(self.roles.iter().cloned())) }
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
        if !metadata.is_empty() {
            identity = identity.with_metadata(metadata).ok()?;
        }
        Some(identity)
    }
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

pub(crate) struct StatelessSsoRuntime {
    cookie_name: String,
    cookie_domain: Option<String>,
    cookie_secure: bool,
    ttl: Duration,
    crypto: Crypto,
    guard: GuardName,
    revocation_check: Option<RevocationHook>,
    verified: RwLock<HashMap<String, StatelessSsoClaims>>,
}

impl StatelessSsoRuntime {
    pub(crate) fn from_config(
        sso: &FlySsoConfig,
        guard: GuardName,
        cookie_secure: bool,
        default_ttl: Duration,
    ) -> Result<Self, String> {
        let key = sso.shared_key.as_ref().ok_or_else(|| {
            "sso.stateless requires sso.shared_key (or sso.cookie_key) with at least 64 bytes base64"
                .to_owned()
        })?;
        let app_key = AppKey::from_base64(key.expose_secret()).map_err(|_| {
            "sso.shared_key must be valid base64 encoding at least 64 bytes (high-entropy, same format as app.key)"
                .to_owned()
        })?;
        let ttl = sso
            .stateless_ttl_secs
            .map(Duration::from_secs)
            .unwrap_or(default_ttl);
        Ok(Self {
            cookie_name: sso.effective_cookie_name().to_owned(),
            cookie_domain: sso.normalized_cookie_domain(),
            cookie_secure,
            ttl,
            crypto: Crypto::new(app_key),
            guard,
            revocation_check: sso.revocation_check.clone(),
            verified: RwLock::new(HashMap::new()),
        })
    }

    pub(crate) fn guard(&self) -> &GuardName {
        &self.guard
    }

    pub(crate) fn ttl(&self) -> Duration {
        self.ttl
    }

    pub(crate) fn seal(&self, claims: &StatelessSsoClaims) -> Result<String, String> {
        let bytes = serde_json::to_vec(claims).map_err(|e| e.to_string())?;
        let purpose = format!("{PURPOSE_PREFIX}{}", self.cookie_name);
        let token = self
            .crypto
            .encrypt(&purpose, &bytes)
            .map_err(|e| e.to_string())?;
        if token.len() > MAX_COOKIE_VALUE_BYTES {
            return Err("stateless SSO cookie exceeds maximum browser cookie size".to_owned());
        }
        Ok(token)
    }

    pub(crate) fn unseal(&self, token: &str, now_unix: i64) -> Option<StatelessSsoClaims> {
        if token.is_empty() || token.len() > MAX_COOKIE_VALUE_BYTES {
            return None;
        }
        let purpose = format!("{PURPOSE_PREFIX}{}", self.cookie_name);
        let plaintext = self.crypto.decrypt(&purpose, token).ok()?;
        let claims: StatelessSsoClaims = serde_json::from_slice(&plaintext).ok()?;
        if claims.v != CLAIMS_VERSION || claims.user_id.is_empty() || claims.exp <= now_unix {
            return None;
        }
        Some(claims)
    }

    pub(crate) async fn verify_headers(&self, headers: &HeaderMap) -> Option<StatelessSsoClaims> {
        let token = extract_cookie(headers, &self.cookie_name)?;
        let now = now_unix()?;
        let claims = self.unseal(&token, now)?;
        if let Some(hook) = &self.revocation_check {
            if (hook.0)(&claims).await {
                self.evict_user(&claims.user_id);
                return None;
            }
        }
        self.remember(&claims, now);
        Some(claims)
    }

    pub(crate) fn cached_claims(
        &self,
        user_id: &str,
        tenant: Option<&str>,
    ) -> Option<StatelessSsoClaims> {
        let now = now_unix()?;
        let guard = self.verified.read().ok()?;
        let claims = guard.get(user_id)?;
        if claims.exp <= now || claims.tenant.as_deref() != tenant {
            return None;
        }
        Some(claims.clone())
    }

    pub(crate) async fn is_claims_valid(&self, user_id: &str, tenant: Option<&str>) -> bool {
        let Some(claims) = self.cached_claims(user_id, tenant) else {
            return false;
        };
        if let Some(hook) = &self.revocation_check {
            if (hook.0)(&claims).await {
                self.evict_user(user_id);
                return false;
            }
        }
        true
    }

    pub(crate) fn evict_user(&self, user_id: &str) {
        if let Ok(mut guard) = self.verified.write() {
            guard.remove(user_id);
        }
    }

    pub(crate) fn set_cookie_header(&self, claims: &StatelessSsoClaims) -> Option<HeaderValue> {
        let token = self.seal(claims).ok()?;
        let now = now_unix().unwrap_or(claims.issued_at);
        let max_age = (claims.exp - now).max(0);
        let mut builder = Cookie::build((self.cookie_name.clone(), token))
            .http_only(true)
            .same_site(SameSite::Lax)
            .secure(self.cookie_secure)
            .path("/")
            .max_age(time::Duration::seconds(max_age));
        if let Some(domain) = &self.cookie_domain {
            builder = builder.domain(domain.clone());
        }
        HeaderValue::from_str(&builder.build().to_string()).ok()
    }

    pub(crate) fn clear_cookie_header(&self) -> Option<HeaderValue> {
        let mut builder = Cookie::build((self.cookie_name.clone(), String::new()))
            .http_only(true)
            .same_site(SameSite::Lax)
            .secure(self.cookie_secure)
            .path("/")
            .max_age(time::Duration::ZERO);
        if let Some(domain) = &self.cookie_domain {
            builder = builder.domain(domain.clone());
        }
        HeaderValue::from_str(&builder.build().to_string()).ok()
    }

    fn remember(&self, claims: &StatelessSsoClaims, now_unix: i64) {
        let Ok(mut guard) = self.verified.write() else {
            return;
        };
        if guard.len() >= MAX_CACHED_CLAIMS {
            guard.retain(|_, c| c.exp > now_unix);
            if guard.len() >= MAX_CACHED_CLAIMS {
                guard.clear();
            }
        }
        guard.insert(claims.user_id.clone(), claims.clone());
    }
}

impl StatelessCookieVerifier for StatelessSsoRuntime {
    fn verify<'a>(
        &'a self,
        headers: &'a HeaderMap,
    ) -> Pin<Box<dyn Future<Output = Option<Identity>> + Send + 'a>> {
        Box::pin(async move {
            let claims = self.verify_headers(headers).await?;
            claims.to_identity(self.guard.clone())
        })
    }
}

pub(crate) fn now_unix() -> Option<i64> {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
}

fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    for header in headers.get_all(COOKIE) {
        let Ok(text) = header.to_str() else {
            continue;
        };
        for pair in text.split(';') {
            if let Ok(cookie) = Cookie::parse_encoded(pair.trim().to_owned()) {
                if cookie.name() == name {
                    return Some(cookie.value().to_owned());
                }
            }
        }
    }
    None
}
