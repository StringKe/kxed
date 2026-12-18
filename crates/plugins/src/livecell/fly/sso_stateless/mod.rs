mod claims;
pub(crate) mod hub_logout;
pub(crate) mod mesh_revocation;
mod roles;
pub(crate) mod sliding;
pub(crate) mod verify;

pub(crate) use claims::{now_unix, RevocationHook};
pub use claims::{SsoRevocationCheck, StatelessSsoClaims};

use super::sso::FlySsoConfig;
use crate::auth::{AuthSessions, EntityStore};
use axum::http::HeaderValue;
use claims::CLAIMS_VERSION;
use kxed_core::auth::EntityUid;
use kxed_core::crypto::{AppKey, Crypto};
use kxed_core::{ExposeSecret, GuardName};
use std::collections::{BTreeSet, HashMap};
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
    max_lifetime: Duration,
    crypto: Crypto,
    guard: GuardName,
    principal_type: Option<String>,
    revocation_check: Option<RevocationHook>,
    pub(super) mesh_revocation_check: RwLock<Option<mesh_revocation::MeshRevocationHook>>,
    hub_session_ender: RwLock<Option<hub_logout::HubSessionEnder>>,
    #[cfg(feature = "mesh")]
    pub(super) hub_broadcaster: RwLock<Option<mesh_revocation::wire::HubRevocationBroadcaster>>,
    local_sessions: Option<Arc<AuthSessions>>,
    entity_store: Option<Arc<dyn EntityStore>>,
    verified: RwLock<HashMap<String, StatelessSsoClaims>>,
    synced_roles: RwLock<HashMap<String, SyncedRoleEntry>>,
    /// 写边、撤边与快照后补边串行执行：补边若与撤销或降级交错，会把刚撤掉的边写回去并残留到旧 Cookie 过期。
    role_writes: tokio::sync::Mutex<()>,
}

impl StatelessSsoRuntime {
    pub(crate) fn from_config(
        sso: &FlySsoConfig,
        guard: GuardName,
        cookie_secure: bool,
        _default_ttl: Duration,
    ) -> Result<Self, String> {
        let key = sso.shared_key.as_ref().ok_or_else(|| {
            "sso.stateless requires sso.shared_key (or sso.cookie_key) with at least 64 bytes base64"
                .to_owned()
        })?;
        let app_key = AppKey::from_base64(key.expose_secret()).map_err(|_| {
            "sso.shared_key must be valid base64 encoding at least 64 bytes (high-entropy, same format as app.key)"
                .to_owned()
        })?;
        let (ttl, max_lifetime) = sso.effective_stateless_window();
        Ok(Self {
            cookie_name: sso.effective_cookie_name().to_owned(),
            cookie_domain: sso.normalized_cookie_domain(),
            cookie_secure,
            ttl,
            max_lifetime,
            crypto: Crypto::new(app_key),
            guard,
            principal_type: sso.principal_type.clone(),
            revocation_check: sso.revocation_check.clone(),
            mesh_revocation_check: RwLock::new(None),
            hub_session_ender: RwLock::new(None),
            #[cfg(feature = "mesh")]
            hub_broadcaster: RwLock::new(None),
            local_sessions: None,
            entity_store: None,
            verified: RwLock::new(HashMap::new()),
            synced_roles: RwLock::new(HashMap::new()),
            role_writes: tokio::sync::Mutex::new(()),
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

    pub(crate) fn max_lifetime(&self) -> Duration {
        self.max_lifetime
    }

    pub(crate) fn cookie_name(&self) -> &str {
        &self.cookie_name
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
        if let Some(abs_exp) = claims.abs_exp {
            if abs_exp <= now_unix || claims.exp > abs_exp {
                return None;
            }
        }
        Some(claims)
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

    pub(super) fn remember(&self, claims: &StatelessSsoClaims, now_unix: i64) {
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

#[cfg(test)]
#[tokio::test]
async fn full_snapshots_preserve_only_the_current_local_role_sets() {
    use crate::auth::{AuthSyncSpoke, AuthzDeltaSnapshot};
    use crate::livecell::{fly_access_schema_fragment, FlyAccountPlugin, FlyAccounts, Tenancy};
    use kxed_core::auth::{EntityTypeSchema, SchemaFragment};
    use kxed_core::testing::PluginHarness;
    use kxed_core::SecretString;

    let sso = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_name("kxed_sso")
        .with_cookie_domain(".example.com")
        .with_cookie_key(SecretString::from(AppKey::generate_base64().unwrap()))
        .with_login_url("https://hub.example.com/account/login")
        .with_allowed_redirect_hosts(["spoke.example.com"]);
    let fly = FlyAccountPlugin::stateless_spoke("/account", "/admin/work")
        .unwrap()
        .with_tenancy(Tenancy::Single)
        .with_sso(sso)
        .with_schema_fragment(
            SchemaFragment::new(None)
                .with_entity(EntityTypeSchema::new("user").with_member_of(["Role"])),
        )
        .with_schema_fragment(fly_access_schema_fragment());
    let mut running = PluginHarness::new()
        .config_override("app.slug", "spoke_local_roles")
        .config_override("app.key", AppKey::generate_base64().unwrap().as_str())
        .config_override("session.cookie.secure", false)
        .config_override("auth.sync.mode", "spoke")
        .plugin(fly)
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    let installed = running.state::<FlyAccounts>().unwrap().installed().unwrap();
    let local = installed.stateless_sso.as_ref().unwrap();
    let spoke = running.state::<AuthSyncSpoke>().unwrap();
    let store = spoke.authorizer().store();
    let now = now_unix().unwrap();
    let rounds: [[&[&str]; 2]; 3] = [
        [&["reader", "author"], &["support"]],
        [&["reader"], &["editor", "support"]],
        [&["author"], &[]],
    ];
    for (round, expected) in rounds.into_iter().enumerate() {
        for (name, roles) in ["alpha", "beta"].into_iter().zip(expected) {
            let data =
                StatelessSsoClaims::new(name, now, now + 600).with_roles(roles.iter().copied());
            local.sync_roles_to_entity_store(&data).await;
        }
        for after in [false, true] {
            if after {
                spoke
                    .apply_delta(&AuthzDeltaSnapshot {
                        revision: 1_000_000 * (round as u64 + 1),
                        is_full: true,
                        ..AuthzDeltaSnapshot::default()
                    })
                    .await
                    .unwrap();
            }
            for (name, roles) in ["alpha", "beta"].into_iter().zip(expected) {
                let user = EntityUid::new("user", name).unwrap();
                let rows = store
                    .load_closure(std::slice::from_ref(&user), now * 1_000_000)
                    .await
                    .unwrap();
                let actual = rows
                    .into_iter()
                    .find(|row| row.uid == user)
                    .map(|row| row.parents)
                    .unwrap_or_default();
                let wanted: BTreeSet<_> = roles
                    .iter()
                    .map(|&role| EntityUid::new("Role", role).unwrap())
                    .collect();
                assert_eq!(actual, wanted, "round={round} after={after} name={name}");
            }
        }
    }
    running.shutdown().await.unwrap();
}
