mod claims;
pub(crate) mod mesh_revocation;
mod roles;

pub(crate) use claims::{now_unix, RevocationHook};
pub use claims::{SsoRevocationCheck, StatelessSsoClaims};

use super::sso::FlySsoConfig;
use crate::auth::{
    AuthKind, AuthSessions, EntityStore, StatelessCookieVerifier, VerifiedStatelessCookie,
};
use axum::http::{HeaderMap, HeaderValue};
use claims::{extract_cookie, CLAIMS_VERSION};
use kxed_core::auth::EntityUid;
use kxed_core::crypto::{AppKey, Crypto};
use kxed_core::{ExposeSecret, GuardName};
use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tower_cookies::cookie::SameSite;
use tower_cookies::Cookie;

const PURPOSE_PREFIX: &str = "kxed fly stateless sso v1:";
const MAX_COOKIE_VALUE_BYTES: usize = 3_800;
const MAX_CACHED_CLAIMS: usize = 4_096;

type SyncedRoleEntry = (EntityUid, i64, BTreeSet<EntityUid>);

pub(crate) struct StatelessSsoRuntime {
    cookie_name: String,
    cookie_domain: Option<String>,
    cookie_secure: bool,
    ttl: Duration,
    crypto: Crypto,
    guard: GuardName,
    principal_type: Option<String>,
    revocation_check: Option<RevocationHook>,
    pub(super) mesh_revocation_check: RwLock<Option<RevocationHook>>,
    #[cfg(feature = "mesh")]
    pub(super) hub_broadcaster: RwLock<Option<mesh_revocation::wire::HubRevocationBroadcaster>>,
    local_sessions: Option<Arc<AuthSessions>>,
    entity_store: Option<Arc<dyn EntityStore>>,
    verified: RwLock<HashMap<String, StatelessSsoClaims>>,
    synced_roles: RwLock<HashMap<String, SyncedRoleEntry>>,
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
            principal_type: sso.principal_type.clone(),
            revocation_check: sso.revocation_check.clone(),
            mesh_revocation_check: RwLock::new(None),
            #[cfg(feature = "mesh")]
            hub_broadcaster: RwLock::new(None),
            local_sessions: None,
            entity_store: None,
            verified: RwLock::new(HashMap::new()),
            synced_roles: RwLock::new(HashMap::new()),
        })
    }

    pub(crate) fn with_entity_store(mut self, store: Arc<dyn EntityStore>) -> Self {
        self.entity_store = Some(store);
        self
    }

    pub(crate) fn with_principal_type(mut self, principal_type: Option<String>) -> Self {
        self.principal_type = principal_type;
        self
    }

    pub(crate) fn with_local_sessions(mut self, sessions: Arc<AuthSessions>) -> Self {
        self.local_sessions = Some(sessions);
        self
    }

    pub(crate) fn effective_principal_type<'a>(
        &'a self,
        claims: &'a StatelessSsoClaims,
    ) -> &'a str {
        self.principal_type
            .as_deref()
            .or(claims.principal_type.as_deref())
            .unwrap_or(self.guard.as_str())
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

    pub(crate) async fn is_revoked_or_inactive(&self, claims: &StatelessSsoClaims) -> bool {
        if let Some(hook) = &self.revocation_check {
            if (hook.0)(claims).await {
                self.evict_user(&claims.user_id);
                self.revoke_synced_roles(&claims.user_id).await;
                return true;
            }
        }
        let mesh_hook = self
            .mesh_revocation_check
            .read()
            .ok()
            .and_then(|slot| slot.clone());
        if let Some(hook) = mesh_hook {
            if (hook.0)(claims).await {
                self.evict_matching(claims);
                return true;
            }
        }
        if let Some(auth) = &self.local_sessions {
            let active = if let Some(sid) = claims.session_id.as_deref() {
                matches!(
                    auth.session_in_store(sid).await,
                    Ok(Some(rec))
                        if rec.kind == AuthKind::Session
                            && rec.subject == claims.user_id
                            && rec.tenant.as_deref() == claims.tenant.as_deref()
                )
            } else {
                matches!(
                    auth.sessions(&claims.user_id).await,
                    Ok(list)
                        if list.iter().any(|rec| {
                            rec.kind == AuthKind::Session
                                && rec.subject == claims.user_id
                                && rec.tenant.as_deref() == claims.tenant.as_deref()
                        })
                )
            };
            if !active {
                self.evict_matching(claims);
                return true;
            }
        }
        false
    }

    pub(crate) async fn verify_token(&self, token: &str) -> Option<StatelessSsoClaims> {
        let now = now_unix()?;
        let claims = self.unseal(token, now)?;
        if self.is_revoked_or_inactive(&claims).await {
            return None;
        }
        self.remember(&claims, now);
        self.sync_roles_to_entity_store(&claims).await;
        Some(claims)
    }

    pub(crate) async fn verify_headers(&self, headers: &HeaderMap) -> Option<StatelessSsoClaims> {
        let token = extract_cookie(headers, &self.cookie_name)?;
        self.verify_token(&token).await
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
        !self.is_revoked_or_inactive(&claims).await
    }

    pub(crate) async fn revalidate_identity(&self, identity: &kxed_core::Identity) -> Option<bool> {
        if identity.is_expired_at(kxed_core::clock::now()) {
            return Some(false);
        }
        if identity.scheme() != "sso" || identity.guard() != &self.guard {
            return Some(true);
        }
        if self.revocation_check.is_none() && self.local_sessions.is_none() {
            return Some(true);
        }
        let claims = self
            .cached_claims(identity.subject(), identity.tenant())
            .unwrap_or_else(|| claims::claims_from_identity(identity));
        Some(!self.is_revoked_or_inactive(&claims).await)
    }

    pub(crate) fn evict_user(&self, user_id: &str) {
        if let Ok(mut guard) = self.verified.write() {
            guard.remove(user_id);
        }
    }

    pub(crate) fn evict_session(&self, user_id: &str, session_id: &str) {
        if let Ok(mut guard) = self.verified.write() {
            if guard
                .get(user_id)
                .is_some_and(|c| c.session_id.as_deref() == Some(session_id))
            {
                guard.remove(user_id);
            }
        }
    }

    fn evict_matching(&self, claims: &StatelessSsoClaims) {
        if let Ok(mut guard) = self.verified.write() {
            if guard.get(&claims.user_id) == Some(claims) {
                guard.remove(&claims.user_id);
            }
        }
    }

    fn cookie_header(&self, value: String, max_age: time::Duration) -> Option<HeaderValue> {
        let mut builder = Cookie::build((self.cookie_name.clone(), value))
            .http_only(true)
            .same_site(SameSite::Lax)
            .secure(self.cookie_secure)
            .path("/")
            .max_age(max_age);
        if let Some(domain) = &self.cookie_domain {
            builder = builder.domain(domain.clone());
        }
        HeaderValue::from_str(&builder.build().to_string()).ok()
    }

    pub(crate) fn set_cookie_header(&self, claims: &StatelessSsoClaims) -> Option<HeaderValue> {
        let token = self.seal(claims).ok()?;
        let max_age = (claims.exp - now_unix().unwrap_or(claims.issued_at)).max(0);
        self.cookie_header(token, time::Duration::seconds(max_age))
    }

    pub(crate) fn clear_cookie_header(&self) -> Option<HeaderValue> {
        self.cookie_header(String::new(), time::Duration::ZERO)
    }

    fn remember(&self, claims: &StatelessSsoClaims, now_unix: i64) {
        if let Ok(guard) = self.verified.read() {
            if guard.get(&claims.user_id) == Some(claims) {
                return;
            }
        }
        if let Ok(mut guard) = self.verified.write() {
            if guard.get(&claims.user_id) == Some(claims) {
                return;
            }
            if guard.len() >= MAX_CACHED_CLAIMS {
                guard.retain(|_, c| c.exp > now_unix);
                if guard.len() >= MAX_CACHED_CLAIMS {
                    guard.clear();
                }
            }
            guard.insert(claims.user_id.clone(), claims.clone());
        }
    }
}

impl StatelessCookieVerifier for StatelessSsoRuntime {
    fn verify<'a>(
        &'a self,
        headers: &'a HeaderMap,
    ) -> Pin<Box<dyn Future<Output = Option<VerifiedStatelessCookie>> + Send + 'a>> {
        Box::pin(async move {
            let claims = self.verify_headers(headers).await?;
            let principal_type = self
                .principal_type
                .clone()
                .or_else(|| claims.principal_type.clone());
            let identity = claims.to_identity(self.guard.clone())?;
            Some(VerifiedStatelessCookie {
                identity,
                principal_type,
            })
        })
    }

    fn revalidate<'a>(
        &'a self,
        identity: &'a kxed_core::Identity,
    ) -> Pin<Box<dyn Future<Output = Option<bool>> + Send + 'a>> {
        Box::pin(async move { self.revalidate_identity(identity).await })
    }

    fn clear_cookie_header(&self, headers: &HeaderMap) -> Option<HeaderValue> {
        extract_cookie(headers, &self.cookie_name)?;
        StatelessSsoRuntime::clear_cookie_header(self)
    }
}
