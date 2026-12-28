//! 跨插件适配器与 `IdentityPlugin` 单元测试（AuthValidator / HubPAT / MCP / JSON-RPC / OIDC / Cedar / Fly / Plugin）。

use super::{CedarIdentitySubscriber, IdentityAuthValidator};
use crate::auth::{
    AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessionValidator, StoredAuthSession,
};
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::config::{IdentityConfig, RuntimePolicyOverrides};
use crate::identity::hooks::RiskCtx;
use crate::identity::model::{IdentityType, UserKind, UserStatus};
use crate::identity::plugin::{IdentityPlugin, apply_runtime_overrides};
use crate::identity::service::{IdentityHandle, IdentityService};
use crate::identity::store::MemoryIdentityStore;
use crate::identity::tenancy::TenancyService;
use crate::identity::types::RegisterRequest;
use kxed_core::crypto::{AppKey, AppKeyRing};
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::{ConfigLoader, GuardName, ProcessLocalSurface, SecretString};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn mk_handle() -> (IdentityHandle, TenancyService) {
    let raw_key: [u8; 64] = std::array::from_fn(|i| (i as u8).wrapping_mul(29).wrapping_add(13));
    let ring = AppKeyRing::new(AppKey::from_bytes(&raw_key).unwrap(), None);
    let svc = IdentityService::new(
        Arc::new(MemoryIdentityStore::new()),
        IdentityConfig::default(),
        ring,
    )
    .unwrap();
    let handle = IdentityHandle::new(svc);
    let tenancy = TenancyService::new(handle.clone());
    (handle, tenancy)
}

async fn seed_user(handle: &IdentityHandle, username: &str) -> crate::identity::model::User {
    handle
        .register(RegisterRequest {
            realm_id: "default".to_owned(),
            kind: UserKind::Staff,
            identity_type: IdentityType::Username,
            identifier: username.to_owned(),
            scope_override: None,
            password: Some(SecretString::from("StrongPassword#123".to_owned())),
            display_name: Some("Staff User".to_owned()),
            preferred_locale: Some("en-US".to_owned()),
            timezone: Some("UTC".to_owned()),
            verified: true,
            verified_source: Some("test".to_owned()),
            is_must_rotate_password: false,
            risk: RiskCtx::default(),
            actor: AuditActorStamp::system(),
        })
        .await
        .unwrap()
        .0
}

#[tokio::test]
async fn auth_validator_and_cedar_subscriber_react_to_lifecycle_events() {
    let (handle, _) = mk_handle();
    let invalidated = Arc::new(AtomicUsize::new(0));
    let cleared = Arc::new(AtomicUsize::new(0));
    let inv_c = Arc::clone(&invalidated);
    let clr_c = Arc::clone(&cleared);
    let cedar = CedarIdentitySubscriber::new()
        .with_on_invalidate(move |_| {
            inv_c.fetch_add(1, Ordering::SeqCst);
        })
        .with_on_clear_permissions(move |_| {
            clr_c.fetch_add(1, Ordering::SeqCst);
        });
    cedar.attach(handle.events());

    let user = seed_user(&handle, "validator_u").await;
    let validator = IdentityAuthValidator::new(handle.clone()).with_realm("default");
    let now = UtcTimestamp::now().as_unix_secs();
    let stored = StoredAuthSession {
        info: AuthSessionInfo {
            id: "sess-1".to_owned(),
            guard: GuardName::new("default").unwrap(),
            subject: user.id.to_string(),
            tenant: None,
            kind: AuthKind::Session,
            device: "web".to_owned(),
            abilities: vec![],
            created_at: now,
            created_at_ms: now * 1000,
            expires_at: now + 3600,
            last_seen_at: now,
            idle_secs: 3600,
            remember: false,
            impersonator: None,
            ip: None,
            user_agent: None,
            amr: vec!["pwd".to_owned()],
        },
        principal: AuthPrincipal::new(user.id.to_string())
            .with_security_stamp(user.security_stamp.clone()),
        token_hash: None,
        cookie_id: None,
    };
    assert!(validator.is_valid(&stored).await.unwrap());

    handle
        .set_user_status(
            user.id,
            UserStatus::Suspended,
            Some("hr_offboard".to_owned()),
            &AuditActorStamp::system(),
        )
        .await
        .unwrap();
    assert!(!validator.is_valid(&stored).await.unwrap());
    assert!(cedar.is_user_invalidated(user.id));
    assert_eq!(invalidated.load(Ordering::SeqCst), 1);

    // 软删后恢复必须触发清权回调，防止旧角色重新生效。
    handle
        .delete_or_erase_account(crate::identity::types::DeleteAccountRequest {
            user_id: user.id,
            mode: Some(crate::identity::config::DeleteMode::SoftDelete),
            reason: "cleanup".to_owned(),
            actor: AuditActorStamp::system(),
        })
        .await
        .unwrap();
    handle
        .set_user_status(
            user.id,
            UserStatus::Active,
            None,
            &AuditActorStamp::system(),
        )
        .await
        .unwrap();
    assert_eq!(cleared.load(Ordering::SeqCst), 1);
    assert!(!cedar.is_user_invalidated(user.id));
}

#[cfg(all(
    feature = "auth-sync",
    feature = "rpc-mcp",
    feature = "rpc-jsonrpc",
    feature = "auth-oauth-provider"
))]
#[tokio::test]
async fn hub_pat_mcp_jsonrpc_and_oidc_adapters_work() {
    use super::{
        IdentityHubPatVerifier, IdentityJsonRpcAuthenticator, IdentityMcpAuthenticator,
        IdentityOAuthSubjectSource,
    };
    use crate::auth::provider::OAuthSubjectSource;
    use crate::auth::sync::HubPatVerifier;
    use crate::identity::types::IssueApiKeyRequest;
    use crate::rpc::jsonrpc::JsonRpcAuthenticator;
    use crate::rpc::mcp::{RestrictedMcpAuthenticator, RestrictedMcpRequest};
    use kxed_core::ExposeSecret;
    use std::time::Duration;

    let (handle, _) = mk_handle();
    let user = seed_user(&handle, "api_admin").await;
    let issued = handle
        .issue_api_key(IssueApiKeyRequest {
            user_id: user.id,
            label: "ops-key".to_owned(),
            abilities: vec!["orders.read".to_owned()],
            tenant_id: Some("hq".to_owned()),
            ttl: Duration::from_secs(86_400),
            allowed_cidrs: vec![],
            rate_limit_per_min: None,
            on_behalf_of_allowed: true,
            actor: AuditActorStamp::system(),
        })
        .await
        .unwrap();
    let raw_key = issued.raw_token.expose_secret().to_owned();

    let hub_pat = IdentityHubPatVerifier::new(handle.clone(), "admin");
    let pat_res = hub_pat.verify("spoke-a", &raw_key).await.unwrap();
    assert_eq!(pat_res.subject, user.id.to_string());
    assert!(pat_res.has_ability("orders.read"));
    assert!(hub_pat.verify("", &raw_key).await.is_err());

    let mcp = IdentityMcpAuthenticator::new(handle.clone()).with_principal_type("Employee");
    let req = RestrictedMcpRequest {
        method: "tools/call".to_owned(),
        tool_name: Some("list_orders".to_owned()),
        request_id: "req-1".to_owned(),
        client_ip: None,
    };
    let app_ctx = kxed_core::AppCtx::new(kxed_core::plugin::AppState::default());
    let mcp_id = mcp.authenticate(&app_ctx, &raw_key, &req).await.unwrap();
    assert_eq!(mcp_id.principal.entity_type(), "Employee");
    assert_eq!(mcp_id.tenant.as_deref(), Some("hq"));
    assert!(mcp_id.scopes.contains("orders.read"));

    let rpc = IdentityJsonRpcAuthenticator::new(handle.clone()).with_realm("default");
    let mut headers = kxed_core::http::HeaderMap::new();
    headers.insert(
        kxed_core::http::header::AUTHORIZATION,
        format!("Bearer {raw_key}").parse().unwrap(),
    );
    let caller = rpc.authenticate(&app_ctx, &headers).await.unwrap();
    assert_eq!(caller.subject, user.id.to_string());
    assert!(caller.has_scope("orders.read"));

    let oidc = IdentityOAuthSubjectSource::new(handle.clone(), "/login")
        .with_client_access_check(|_, client| client == "growth")
        .with_app_roles_resolver(|_, _| Some(vec!["admin".to_owned()]));
    assert!(
        oidc.check_client_access_for_identity(&user.id.to_string(), "growth")
            .await
            .unwrap()
    );
    assert!(
        !oidc
            .check_client_access_for_identity(&user.id.to_string(), "denied")
            .await
            .unwrap()
    );
    let claims = oidc
        .load_subject_claims(&user.id.to_string(), &["profile".to_owned()], "growth")
        .await
        .unwrap()
        .expect("claims");
    assert_eq!(claims.preferred_username.as_deref(), Some("api_admin"));
    let extra = oidc
        .extra_revocation_claims(&user.id.to_string())
        .await
        .unwrap();
    assert_eq!(extra.get("kind").and_then(|v| v.as_str()), Some("staff"));
}

#[cfg(feature = "livecell-fly")]
#[tokio::test]
async fn fly_account_admin_and_api_token_adapters_work() {
    use super::{FlyIdentityAdapter, IdentityApiTokenService};
    use kxed_livecell::fly::account::{
        AccountAdmin, AccountError, AccountLogin, AccountService, ApiTokenError, ApiTokenService,
        IssueApiTokenRequest, NewAccount, UserListSort,
    };
    use kxed_livecell::sdui::Viewer;

    let (handle, tenancy) = mk_handle();
    let fly = FlyIdentityAdapter::new(handle.clone()).with_tenancy(tenancy);
    assert!(fly.admin_ref().is_some());
    assert!(fly.set_guard("admin"));

    let uid = fly
        .create_user(NewAccount {
            username: "fly_boss",
            display_name: "Fly Boss",
            password: "StrongPassword#123",
        })
        .await
        .unwrap();
    let logged = fly
        .login("fly_boss", "StrongPassword#123", None)
        .await
        .unwrap();
    let principal = match logged {
        AccountLogin::Authenticated(p) => p,
        AccountLogin::Challenge(_) => panic!("unexpected challenge"),
    };
    let viewer = Viewer::authenticated(principal.subject.clone()).with_guard("admin");
    assert!(
        fly.is_session_valid(&viewer, &principal.security_stamp)
            .await
            .unwrap()
    );
    let profile = fly.profile(&viewer).await.unwrap();
    assert_eq!(profile.display_name, "Fly Boss");
    fly.update_profile(&viewer, "Chief Boss").await.unwrap();
    assert_eq!(
        fly.profile(&viewer).await.unwrap().display_name,
        "Chief Boss"
    );

    assert!(
        fly.provision_tenant("org1", "Org One", uid, "owner")
            .await
            .unwrap()
    );
    assert_eq!(fly.tenants(&viewer).await.unwrap().len(), 1);
    assert!(fly.select_tenant(&viewer, "org1").await.is_ok());
    // LastManager 保护：最后一名 owner 不可降权或移出。
    assert_eq!(
        fly.update_member_in_tenant(uid, "org1", "viewer").await,
        Err(AccountError::LastManager)
    );
    let (users, total) = fly
        .list_users_page(None, UserListSort::id_asc(), 0, 10)
        .await
        .unwrap();
    assert_eq!(total, 1);
    assert_eq!(users[0].id, uid);

    let rekey = fly.rekey_totp().await.unwrap();
    assert_eq!(rekey.unreadable, 0);

    // ApiTokenService 适配：禁止模拟登录签发、正常签发/列举/吊销。
    let tokens = IdentityApiTokenService::new(handle.clone());
    let imp_viewer = Viewer::authenticated(uid.to_string()).with_impersonator("999");
    let err = tokens
        .issue(
            &imp_viewer,
            IssueApiTokenRequest {
                name: "bad".to_owned(),
                abilities: vec![],
                expires_in_days: 7,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(err, ApiTokenError::ImpersonationForbidden);

    let issued = tokens
        .issue(
            &viewer,
            IssueApiTokenRequest {
                name: "cli-token".to_owned(),
                abilities: vec![],
                expires_in_days: 7,
            },
        )
        .await
        .unwrap();
    assert_eq!(tokens.list(&viewer).await.unwrap().len(), 1);
    tokens.revoke(&viewer, &issued.summary.id).await.unwrap();
    assert!(tokens.list(&viewer).await.unwrap().is_empty());
}

#[tokio::test]
async fn plugin_process_local_surfaces_and_runtime_overrides_work() {
    let cfg_repo = ConfigLoader::new()
        .read_files(false)
        .read_dotenv(false)
        .read_process_environment(false)
        .load()
        .unwrap();
    let probe = ProcessLocalProbe::new(cfg_repo, vec![]);

    let cached_cfg = IdentityConfig {
        session_read_cache_ttl_secs: Some(30),
        ..IdentityConfig::default()
    };
    let plugin = IdentityPlugin::with_memory().with_config(cached_cfg);
    assert_eq!(plugin.name(), "identity");
    let surfaces = plugin.process_local_surfaces(&probe).unwrap();
    assert!(
        surfaces
            .iter()
            .any(|u| u.surface == ProcessLocalSurface::Identity)
    );
    assert!(
        surfaces
            .iter()
            .any(|u| u.surface == ProcessLocalSurface::Cache)
    );

    let custom_plugin = IdentityPlugin::with_store(Arc::new(MemoryIdentityStore::new()))
        .with_config(IdentityConfig::default());
    let injected_surfaces = custom_plugin.process_local_surfaces(&probe).unwrap();
    assert_eq!(injected_surfaces.len(), 1);
    assert_eq!(injected_surfaces[0].surface, ProcessLocalSurface::Identity);

    let (handle, _) = mk_handle();
    let ov = RuntimePolicyOverrides {
        self_registration_enabled: Some(false),
        ..RuntimePolicyOverrides::default()
    };
    apply_runtime_overrides(&handle, ov);
    let reg_err = handle
        .register(RegisterRequest {
            realm_id: "default".to_owned(),
            kind: UserKind::Member,
            identity_type: IdentityType::Username,
            identifier: "blocked_u".to_owned(),
            scope_override: None,
            password: None,
            display_name: None,
            preferred_locale: None,
            timezone: None,
            verified: true,
            verified_source: None,
            is_must_rotate_password: false,
            risk: RiskCtx::default(),
            actor: AuditActorStamp::system(),
        })
        .await
        .unwrap_err();
    assert_eq!(reg_err.machine_code(), "feature_disabled");
}
