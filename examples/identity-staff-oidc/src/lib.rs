//! 员工统一身份示例：单应用接入四表身份内核、Fly 管理后台、Passkey、OIDC Provider 与受限 MCP。

#[cfg(test)]
mod tests;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kxed::auth::{ActionSchema, EntityTypeSchema, SchemaRegistry};
use kxed::crypto::{AppKey, AppKeyRing};
use kxed::plugins::auth::provider::{OAuthProviderPlugin, SigningKey, SigningKeySet};
use kxed::plugins::auth::{AuthPlugin, CedarAuthorizer, MemoryAuthStore};
use kxed::plugins::identity::factors::WebauthnPasskeyVerifier;
use kxed::plugins::identity::{
    IdentityConfig, IdentityHandle, IdentityMcpAuthenticator, IdentityOidcSubjects, IdentityPlugin,
    IdentityRule, IdentityService, MemoryIdentityStore, PasskeyRealmConfig, RealmConfig, UserKind,
};
use kxed::plugins::livecell::{FlyAccountPlugin, LivecellPlugin};
use kxed::plugins::rpc::mcp::McpPlugin;
use kxed::plugins::session::SessionPlugin;
use kxed::prelude::*;
use kxed::serde_json::json;
use std::sync::Arc;
use std::time::Duration;

pub const STAFF_REALM: &str = "staff";
pub const STAFF_ENTITY: &str = "Staff::Member";
pub const STAFF_MCP_SCOPE: &str = "staff:mcp.read";
pub const STAFF_WHOAMI_ACTION: &str = r#"Staff::Action::"Whoami""#;
pub const ISSUER: &str = "http://127.0.0.1:8080";
pub const MCP_RESOURCE: &str = "http://127.0.0.1:8080/mcp";
pub const ALLOWED_OIDC_CLIENT: &str = "staff-console";
pub const RESTRICTED_OIDC_CLIENT: &str = "finance-only";

const CEDAR_POLICY: &str = r#"
@id("permit-staff-whoami")
permit(
    principal,
    action == Staff::Action::"Whoami",
    resource
) when {
    context.is_restricted_token
};
"#;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct WhoamiInput {}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct WhoamiOutput {
    pub subject: String,
    pub public_id: String,
    pub realm_id: String,
}

/// 查询当前已鉴权员工主体信息，供受限只读 MCP 经 PAT 调用。
#[query(name = "staff_whoami", internal)]
pub async fn staff_whoami(ctx: &AppCtx, _input: WhoamiInput) -> Result<WhoamiOutput, AppErr> {
    let caller = ctx.require_identity().await?;
    let handle = ctx.require_state::<IdentityHandle>()?;
    let user_id = caller
        .subject()
        .parse::<i64>()
        .map_err(|_| AppErr::unauthorized())?;
    let user = handle
        .store()
        .find_user_by_id(user_id)
        .await
        .map_err(|err| AppErr::internal(err.to_string()))?
        .ok_or_else(AppErr::unauthorized)?;
    Ok(WhoamiOutput {
        subject: user.id.to_string(),
        public_id: user.public_id,
        realm_id: user.realm_id,
    })
}

/// 构造员工 Realm 的统一身份策略（启用 Passkey、TOTP、API Key，关闭公开自助注册）。
pub fn staff_identity_config() -> IdentityConfig {
    let mut cfg = IdentityConfig::default();
    cfg.default_realm = STAFF_REALM.to_owned();
    cfg.policy.self_registration_enabled = false;
    cfg.policy.sessions.web.cookie.secure = false;
    cfg.policy.credentials.passkey.enabled = true;
    cfg.policy.credentials.api_key.enabled = true;
    cfg.policy.credentials.totp.enabled = true;

    let mut realm = RealmConfig::new(STAFF_REALM);
    realm.default_kind = UserKind::Staff;
    realm.identity_rules.insert(
        "employee_no".to_owned(),
        IdentityRule::employee_no_default(),
    );
    // WebAuthn 的 rp_id 必须是域名，不能是 IP。
    let mut passkey = PasskeyRealmConfig::new("localhost", "http://localhost:8080");
    passkey.rp_name = Some("KXED Staff Console".to_owned());
    realm.passkey = Some(passkey);
    cfg.policy.realms.insert(STAFF_REALM.to_owned(), realm);
    cfg
}

/// 组装员工统一身份示例应用：Identity + Fly + Passkey + OIDC Provider + 受限 MCP。
pub fn app(loader: ConfigLoader) -> kxed::Result<App> {
    let raw_key: [u8; 64] = std::array::from_fn(|i| (i as u8).wrapping_mul(13).wrapping_add(7));
    let key = AppKey::from_bytes(&raw_key).map_err(|err| AppErr::internal(err.to_string()))?;
    let keyring = AppKeyRing::new(key, None);
    let identity_cfg = staff_identity_config();

    let store = Arc::new(MemoryIdentityStore::new());
    let shared_service = IdentityService::new(store.clone(), identity_cfg.clone(), keyring.clone())
        .map_err(|err| AppErr::internal(err.to_string()))?;
    let shared_handle = IdentityHandle::new(shared_service);

    let fly_accounts =
        FlyAccountPlugin::with_identity(shared_handle.clone(), STAFF_REALM, "/account", "/admin")
            .map_err(|err| AppErr::internal(err.to_string()))?;
    let auth_store = MemoryAuthStore::new(256).map_err(|err| AppErr::internal(err.to_string()))?;
    let auth_plugin = AuthPlugin::new()
        .with_store(auth_store, fly_accounts.accounts().clone())
        .with_sessions();
    let oidc_subjects = IdentityOidcSubjects::new(shared_handle.clone(), "/account/login")
        .with_realm(STAFF_REALM)
        .with_client_access_check(|_user_id, client_id| client_id == ALLOWED_OIDC_CLIENT);
    let mcp_auth =
        IdentityMcpAuthenticator::new(shared_handle.clone()).with_principal_type(STAFF_ENTITY);

    let loader = apply_demo_overrides(loader)?;
    let keys = generate_ephemeral_es256_keys()?;
    let authorizer = build_authorizer()?;

    Ok(App::new()
        .config(loader)
        .plugin(
            IdentityPlugin::with_store(store)
                .with_config(identity_cfg)
                .with_keyring(keyring)
                .with_passkey_verifier(Arc::new(WebauthnPasskeyVerifier))
                .with_routes_prefix("/api/auth"),
        )
        .plugin(SessionPlugin::new())
        .plugin(auth_plugin.with_authorizer(authorizer))
        .plugin(LivecellPlugin::new())
        .plugin(fly_accounts)
        .plugin(OAuthProviderPlugin::new(oidc_subjects).with_signing_keys(keys))
        .plugin(
            McpPlugin::restricted(mcp_auth)
                .with_query::<staff_whoami>(STAFF_MCP_SCOPE, STAFF_WHOAMI_ACTION)
                .with_resource_metadata_url(format!(
                    "{ISSUER}/.well-known/oauth-protected-resource"
                ))
                .with_timeout(Duration::from_secs(4)),
        ))
}

fn apply_demo_overrides(loader: ConfigLoader) -> kxed::Result<ConfigLoader> {
    Ok(loader
        .with_override("session.cookie.secure", json!(false))
        .and_then(|l| {
            l.with_override(
                "oauth_provider",
                json!({
                    "enabled": true,
                    "issuer": ISSUER,
                    "allow_insecure_http": true,
                    "scopes_supported": ["openid", "profile", "email", STAFF_MCP_SCOPE],
                    "protected_resource": {
                        "enabled": true,
                        "resource": MCP_RESOURCE,
                        "scopes_supported": ["openid", STAFF_MCP_SCOPE]
                    },
                    "clients": [
                        {
                            "client_id": ALLOWED_OIDC_CLIENT,
                            "client_name": "Staff Console",
                            "client_secret": "staff-console-secret",
                            "redirect_uris": ["http://127.0.0.1:8080/callback"],
                            "grant_types": ["authorization_code", "refresh_token", "client_credentials"],
                            "response_types": ["code"],
                            "allowed_scopes": ["openid", "profile", "email", STAFF_MCP_SCOPE],
                            "skip_consent": true,
                            "access_token_format": "jwt",
                            "audiences": [MCP_RESOURCE]
                        },
                        {
                            "client_id": RESTRICTED_OIDC_CLIENT,
                            "client_name": "Finance Only",
                            "client_secret": "finance-only-secret",
                            "redirect_uris": ["http://127.0.0.1:8080/finance/callback"],
                            "grant_types": ["authorization_code"],
                            "response_types": ["code"],
                            "allowed_scopes": ["openid"],
                            "skip_consent": true,
                            "access_token_format": "jwt",
                            "audiences": [MCP_RESOURCE]
                        }
                    ]
                }),
            )
        })
        .map_err(|err| AppErr::internal(err.to_string()))?)
}

fn build_authorizer() -> kxed::Result<Arc<dyn Authorizer>> {
    let mut registry = SchemaRegistry::new();
    registry
        .register_entity(EntityTypeSchema::new(STAFF_ENTITY))
        .map_err(|err| AppErr::internal(err.to_string()))?;
    registry
        .register_action(ActionSchema {
            id: "Staff::Whoami".to_owned(),
            namespace: "Staff".to_owned(),
            name: "Whoami".to_owned(),
            principal_types: vec![STAFF_ENTITY.to_owned()],
            resource_types: vec!["Resource".to_owned()],
            read: true,
            write: false,
            sensitive: false,
        })
        .map_err(|err| AppErr::internal(err.to_string()))?;
    let authorizer = CedarAuthorizer::in_memory(&registry, CEDAR_POLICY)
        .map_err(|err| AppErr::internal(err.to_string()))?;
    Ok(Arc::new(authorizer))
}

fn generate_ephemeral_es256_keys() -> kxed::Result<SigningKeySet> {
    let doc = ring::signature::EcdsaKeyPair::generate_pkcs8(
        &ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING,
        &ring::rand::SystemRandom::new(),
    )
    .map_err(|_| AppErr::internal("failed to generate demo ES256 key"))?;
    let pem = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        STANDARD.encode(doc.as_ref())
    );
    let current = SigningKey::from_ec_p256_pem(Some("staff-es256-v1".to_owned()), &pem)
        .map_err(|err| AppErr::internal(err.to_string()))?;
    Ok(SigningKeySet::new(current, vec![]).map_err(|err| AppErr::internal(err.to_string()))?)
}
