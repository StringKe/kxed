//! 统一身份内核共享测试脚手架与后端无关安全回归矩阵。

mod anonymous_paths;
pub mod cases_01_04;
pub mod cases_05_08;
pub mod cases_09_12;
pub mod cases_13_14;
pub mod cases_15_16;
pub mod cli_and_utils;
pub mod emergency_revoke;
pub mod fake_verifiers;
pub mod guest_purge;
#[cfg(feature = "seaorm-mysql")]
pub mod legacy_tidb;
#[cfg(all(feature = "auth-oauth", feature = "testing"))]
mod oauth_client_verifier;
pub mod realm_re_registration;
pub mod roles;
#[cfg(any(feature = "seaorm-sqlite", feature = "seaorm-mysql"))]
pub mod sql_and_tidb;
#[cfg(all(
    feature = "seaorm-sqlite",
    feature = "seaorm-migration",
    feature = "testing"
))]
pub mod storage_selection;
#[cfg(feature = "auth-passkey")]
mod webauthn_verifier;

use crate::identity::compat::{AuditActorStamp, BlindIndexRing};
use crate::identity::config::{
    AppSessionConfig, CookiePolicy, DeleteMode, IdentityConfig, IdentityRule, PasskeyRealmConfig,
    ReRegistrationPolicy, RealmConfig, ScopeRule, SessionPolicy, SessionTransport,
    WebSessionConfig,
};
use crate::identity::error::IdentityError;
use crate::identity::hooks::{AuthActionKind, IdentityHooks, RiskCtx, RiskDecision};
use crate::identity::model::{IdentityType, User, UserIdentity, UserKind};
use crate::identity::service::{IdentityHandle, IdentityService};
use crate::identity::store::{MemoryIdentityStore, SharedIdentityStore};
use crate::identity::tenancy::TenancyService;
use crate::identity::types::{
    IssueSessionOptions, IssuedSession, LoginOutcome, PasswordLoginRequest, RegisterRequest,
};
use kxed_core::SecretString;
use kxed_core::auth::BoxFuture;
use kxed_core::crypto::{AppKey, AppKeyRing};
use kxed_core::testing::TestClock;
use parking_lot::Mutex;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// 读写锁保护进程级 `TestClock`：不改时钟的用例共享读锁并行，改时钟用例独占写锁防时间跳变串扰。
pub fn clock_rwlock() -> &'static tokio::sync::RwLock<()> {
    static LOCK: OnceLock<tokio::sync::RwLock<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::RwLock::new(()))
}

/// 不改时钟用例的共享读守卫，避免在测试中途受到其他用例 `TestClock` 前移影响。
pub async fn shared_clock_guard() -> tokio::sync::RwLockReadGuard<'static, ()> {
    clock_rwlock().read().await
}

/// 持有独占时钟写锁与 `TestClock` 的守卫，Drop 时自动恢复系统时钟。
pub struct SerialClock {
    _guard: tokio::sync::RwLockWriteGuard<'static, ()>,
    pub clock: TestClock,
}

impl SerialClock {
    pub async fn lock() -> Self {
        let guard = clock_rwlock().write().await;
        let clock = TestClock::new();
        clock.freeze();
        Self {
            _guard: guard,
            clock,
        }
    }

    pub fn advance(&self, by: Duration) {
        self.clock.travel(by);
    }
}

/// 可观测的测试钩子：记录软删恢复清权与风控拦截调用。
#[derive(Default)]
pub struct RecordingHooks {
    pub reopen_cleared_users: Mutex<Vec<i64>>,
    pub deny_next_action: Mutex<Option<(AuthActionKind, String)>>,
    pub erase_blocker: Mutex<Option<String>>,
}

impl RecordingHooks {
    pub fn cleared_users(&self) -> Vec<i64> {
        self.reopen_cleared_users.lock().clone()
    }
}

impl IdentityHooks for RecordingHooks {
    fn before_auth_action<'a>(
        &'a self,
        action: AuthActionKind,
        _risk: &'a RiskCtx,
    ) -> BoxFuture<'a, Result<RiskDecision, IdentityError>> {
        let decision = {
            let mut guard = self.deny_next_action.lock();
            if guard.as_ref().is_some_and(|(a, _)| *a == action) {
                let (_, reason) = guard.take().expect("checked");
                RiskDecision::Deny { reason }
            } else {
                RiskDecision::Allow
            }
        };
        Box::pin(async move { Ok(decision) })
    }

    fn before_erase_user<'a>(
        &'a self,
        _user: &'a User,
    ) -> BoxFuture<'a, Result<(), IdentityError>> {
        let blocker = self.erase_blocker.lock().clone();
        Box::pin(async move {
            if let Some(reason) = blocker {
                return Err(IdentityError::Forbidden(reason));
            }
            Ok(())
        })
    }

    fn on_reopen_clear_permissions<'a>(
        &'a self,
        user: &'a User,
    ) -> BoxFuture<'a, Result<(), IdentityError>> {
        self.reopen_cleared_users.lock().push(user.id);
        Box::pin(async { Ok(()) })
    }
}

/// 统一身份测试上下文，可在 Memory / SQLite / 真实 TiDB 间无缝复用。
pub struct TestIdentityHarness {
    pub store: SharedIdentityStore,
    pub config: IdentityConfig,
    pub service: Arc<IdentityService>,
    pub handle: IdentityHandle,
    pub tenancy: TenancyService,
    pub hooks: Arc<RecordingHooks>,
}

impl TestIdentityHarness {
    pub fn memory() -> Self {
        Self::with_store_and_config(Arc::new(MemoryIdentityStore::new()), default_test_config())
    }

    pub fn with_store_and_config(store: SharedIdentityStore, config: IdentityConfig) -> Self {
        let keyring = test_keyring(b"kxed-identity-test-primary-key!!");
        let hooks = Arc::new(RecordingHooks::default());
        let service = IdentityService::new(store.clone(), config.clone(), keyring)
            .expect("valid test identity service")
            .with_hooks(hooks.clone())
            .with_oauth_verifier(Arc::new(fake_verifiers::FakeOAuthVerifier))
            .with_passkey_verifier(Arc::new(fake_verifiers::FakePasskeyVerifier));
        let service = Arc::new(service);
        let handle = IdentityHandle::from_arc(service.clone());
        let tenancy = TenancyService::new(handle.clone());
        Self {
            store,
            config,
            service,
            handle,
            tenancy,
            hooks,
        }
    }

    pub async fn register_email(
        &self,
        realm: &str,
        email: &str,
        password: &str,
        verified: bool,
    ) -> Result<(User, UserIdentity), IdentityError> {
        self.service
            .register(RegisterRequest {
                realm_id: realm.to_owned(),
                kind: UserKind::Member,
                identity_type: IdentityType::Email,
                identifier: email.to_owned(),
                scope_override: None,
                password: Some(SecretString::from(password.to_owned())),
                display_name: Some("测试用户".to_owned()),
                preferred_locale: Some("zh-CN".to_owned()),
                timezone: Some("Asia/Shanghai".to_owned()),
                verified,
                verified_source: verified.then(|| "email_code".to_owned()),
                is_must_rotate_password: false,
                risk: RiskCtx::default(),
                actor: AuditActorStamp::system(),
            })
            .await
    }

    pub async fn register_phone(
        &self,
        realm: &str,
        phone: &str,
        scope_override: Option<&str>,
        password: &str,
    ) -> Result<(User, UserIdentity), IdentityError> {
        self.service
            .register(RegisterRequest {
                realm_id: realm.to_owned(),
                kind: UserKind::Member,
                identity_type: IdentityType::Phone,
                identifier: phone.to_owned(),
                scope_override: scope_override.map(str::to_owned),
                password: Some(SecretString::from(password.to_owned())),
                display_name: None,
                preferred_locale: None,
                timezone: None,
                verified: true,
                verified_source: Some("sms".to_owned()),
                is_must_rotate_password: false,
                risk: RiskCtx::default(),
                actor: AuditActorStamp::system(),
            })
            .await
    }

    pub async fn login_email(
        &self,
        realm: &str,
        email: &str,
        password: &str,
        opts: IssueSessionOptions,
    ) -> Result<IssuedSession, IdentityError> {
        match self
            .service
            .login_with_password(PasswordLoginRequest {
                realm_id: realm.to_owned(),
                identity_type: IdentityType::Email,
                identifier: email.to_owned(),
                scope_override: None,
                password: SecretString::from(password.to_owned()),
                session: opts,
                risk: RiskCtx::default(),
            })
            .await?
        {
            LoginOutcome::Authenticated(sess) => Ok(sess),
            LoginOutcome::Challenge { .. } => {
                Err(IdentityError::Forbidden("unexpected challenge".to_owned()))
            }
        }
    }
}

fn expand_64(seed: &[u8; 32]) -> [u8; 64] {
    let mut out = [0u8; 64];
    out[..32].copy_from_slice(seed);
    for (i, b) in seed.iter().enumerate() {
        out[32 + i] = b.wrapping_add((i as u8).wrapping_mul(17).wrapping_add(1));
    }
    out
}

pub fn test_keyring(seed: &[u8; 32]) -> AppKeyRing {
    let raw = expand_64(seed);
    AppKeyRing::new(AppKey::from_bytes(&raw).expect("valid seed"), Vec::new())
}

pub fn rotated_keyring(new_seed: &[u8; 32], old_seed: &[u8; 32]) -> AppKeyRing {
    let new_raw = expand_64(new_seed);
    let old_raw = expand_64(old_seed);
    AppKeyRing::new(
        AppKey::from_bytes(&new_raw).expect("valid new seed"),
        vec![AppKey::from_bytes(&old_raw).expect("valid old seed")],
    )
}

pub fn rotated_blind_ring(new_seed: &[u8; 32], old_seed: &[u8; 32]) -> BlindIndexRing {
    BlindIndexRing::from_app_keyring(&rotated_keyring(new_seed, old_seed))
}

fn oauth_identity_rule() -> IdentityRule {
    IdentityRule {
        enabled: true,
        scope: ScopeRule::ByRealm,
        single_active_per_user: false,
        require_verify_on_signup: false,
        auto_link_verified_oauth_email: true,
        re_registration: None,
    }
}

/// 构造覆盖全认证因子、3 个独立 Realm 与多租户的通用测试配置（绝无应用/品牌硬编码）。
pub fn default_test_config() -> IdentityConfig {
    let mut cfg = IdentityConfig {
        enable_auth_events_table: true,
        enable_merges_table: true,
        enable_tenancy_tables: true,
        ..IdentityConfig::default()
    };
    cfg.policy.credentials.password.enabled = true;
    cfg.policy.credentials.totp.enabled = true;
    cfg.policy.credentials.passkey.enabled = true;
    cfg.policy.credentials.otp.enabled = true;
    cfg.policy.credentials.oauth.enabled = true;
    cfg.policy.credentials.api_key.enabled = true;
    cfg.policy.credentials.withdrawal_pin.enabled = true;

    let mut email_rule = IdentityRule::email_default();
    email_rule.scope = ScopeRule::ByRealm;
    email_rule.require_verify_on_signup = false;
    cfg.policy
        .identity_rules
        .insert("email".to_owned(), email_rule);

    let mut phone_rule = IdentityRule::phone_default();
    phone_rule.scope = ScopeRule::ByRealm;
    cfg.policy
        .identity_rules
        .insert("phone".to_owned(), phone_rule);

    let mut username_rule = IdentityRule::username_default();
    username_rule.scope = ScopeRule::Global;
    cfg.policy
        .identity_rules
        .insert("username".to_owned(), username_rule);

    cfg.policy
        .identity_rules
        .insert("google".to_owned(), oauth_identity_rule());
    cfg.policy
        .identity_rules
        .insert("oidc".to_owned(), oauth_identity_rule());

    cfg.policy.erasure.default_delete_mode = DeleteMode::EraseAnonymize;
    cfg.policy.erasure.default_re_registration =
        ReRegistrationPolicy::AllowNewAccount { cooldown_days: 30 };

    let mut member_realm = RealmConfig::new("member");
    member_realm.passkey = Some(PasskeyRealmConfig {
        rp_id: "member.example.test".to_owned(),
        rp_origin: "https://member.example.test".to_owned(),
        rp_name: Some("Member Realm".to_owned()),
        allowed_origins: vec!["https://member.example.test".to_owned()],
    });
    let mut member_sess = SessionPolicy {
        web: WebSessionConfig {
            transport: SessionTransport::CookieOrBearer,
            idle_ttl_secs: 7 * 86_400,
            absolute_ttl_secs: 30 * 86_400,
            cookie: CookiePolicy {
                name: "kxed_member_sid".to_owned(),
                ..CookiePolicy::default()
            },
            ..WebSessionConfig::default()
        },
        app_device: AppSessionConfig {
            idle_ttl_secs: 30 * 86_400,
            absolute_ttl_secs: 90 * 86_400,
            bind_device_id: true,
            single_device_exclusive: false,
            ..AppSessionConfig::default()
        },
        ..SessionPolicy::default()
    };
    member_sess.guest.enabled = true;
    member_sess.guest.idle_ttl_secs = 3600;
    member_sess.guest.absolute_ttl_secs = 7200;
    member_sess.guest.max_creations_per_ip_per_min = 3;
    member_sess.guest.expire_cleanup_days = 1;
    member_realm.sessions = Some(member_sess);
    cfg.policy.realms.insert("member".to_owned(), member_realm);

    let mut admin_realm = RealmConfig::new("admin");
    admin_realm.default_kind = UserKind::Staff;
    let mut admin_sess = SessionPolicy::default();
    admin_sess.web.cookie.name = "kxed_admin_sid".to_owned();
    admin_realm.sessions = Some(admin_sess);
    cfg.policy.realms.insert("admin".to_owned(), admin_realm);

    let mut partner_realm = RealmConfig::new("partner");
    let mut partner_sess = SessionPolicy::default();
    partner_sess.web.cookie.name = "kxed_partner_sid".to_owned();
    partner_realm.sessions = Some(partner_sess);
    cfg.policy
        .realms
        .insert("partner".to_owned(), partner_realm);

    cfg
}
