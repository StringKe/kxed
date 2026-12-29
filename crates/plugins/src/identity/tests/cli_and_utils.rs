//! 运维 CLI、配置校验、标识归一化、发号器、提现 PIN 与事件转发单元测试。

use super::{SerialClock, TestIdentityHarness, default_test_config};
use crate::identity::cli::IdentityCliOps;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::config::IdentityConfig;
use crate::identity::error::IdentityError;
use crate::identity::events::{IdentityEvent, IdentityEventBus};
use crate::identity::model::{IdentityType, UserKind};
use crate::identity::normalize::{
    normalize_identifier, validate_iana_timezone, validate_locale_tag,
};
use crate::identity::public_id::{
    PrefixedRandomGenerator, PublicIdGenerator, RandomDigitsGenerator, SequentialGenerator,
};
use crate::identity::types::{ImportUserRequest, IssueSessionOptions};
use kxed_core::event_bus::{
    EventEmitError, EventEmitFuture, EventEmitter, EventEnvelope, PluginEventBus,
};
use kxed_core::testing::CapturedLogs;
use kxed_core::{ConfigSection, ExposeSecret, SecretString};
use std::sync::Arc;
use std::time::Duration;

struct UnavailableEmitter;

impl EventEmitter for UnavailableEmitter {
    fn emit<'a>(&'a self, _: EventEnvelope) -> EventEmitFuture<'a> {
        Box::pin(async { Err(EventEmitError::Unavailable("down".to_owned())) })
    }
}

fn emit_to_unavailable_bus() {
    let bus = IdentityEventBus::new();
    bus.attach_plugin_event_bus(PluginEventBus::new(Arc::new(UnavailableEmitter)));
    bus.emit(&IdentityEvent::LoginRateLimited {
        realm_id: "member".to_owned(),
        dimension: "ip".to_owned(),
        client_ip: None,
        occurred_at: UtcTimestamp::from_unix_secs(0),
    });
}

fn assert_forward_failure_logged(logs: &CapturedLogs) {
    let events = logs.containing("failed to forward identity event");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["level"], "ERROR");
    assert_eq!(events[0]["event_type"], "identity.login.rate_limited");
}

#[tokio::test]
async fn failed_event_forwarding_is_logged_with_event_type() {
    let (logs, _subscriber) = CapturedLogs::install();
    emit_to_unavailable_bus();
    tokio::task::yield_now().await;
    assert_forward_failure_logged(&logs);
}

#[test]
fn event_forwarding_without_runtime_is_logged() {
    let (logs, _subscriber) = CapturedLogs::install();
    emit_to_unavailable_bus();
    assert_forward_failure_logged(&logs);
}

#[tokio::test]
async fn cli_bootstrap_and_import_ignore_public_signup_switches() {
    let mut cfg = default_test_config();
    cfg.policy.self_registration_enabled = false;
    cfg.policy.invite_only = true;
    let h = TestIdentityHarness::with_store_and_config(
        Arc::new(crate::identity::store::MemoryIdentityStore::new()),
        cfg,
    );
    let cli = IdentityCliOps::new(h.handle.clone());

    let boot = cli
        .bootstrap_admin("admin", "root_admin", None, &AuditActorStamp::system())
        .await
        .expect("bootstrap admin");
    assert!(boot.created);

    cli.import_user(ImportUserRequest {
        realm_id: "member".to_owned(),
        kind: UserKind::Member,
        public_id: None,
        identities: vec![(IdentityType::Email, "hr-emp@example.com".to_owned(), true)],
        initial_password: None,
        is_must_rotate: false,
        display_name: None,
        preferred_locale: None,
        timezone: None,
        actor: AuditActorStamp::system(),
    })
    .await
    .expect("import user");
}

#[tokio::test]
async fn cli_bootstrap_import_revoke_and_dry_run() {
    let h = TestIdentityHarness::memory();
    let cli = IdentityCliOps::new(h.handle.clone());

    let boot = cli
        .bootstrap_admin("admin", "root_admin", None, &AuditActorStamp::system())
        .await
        .expect("bootstrap admin");
    assert!(boot.created);
    assert!(boot.generated_password.is_some());

    let boot2 = cli
        .bootstrap_admin("admin", "root_admin", None, &AuditActorStamp::system())
        .await
        .expect("idempotent bootstrap");
    assert!(!boot2.created);
    assert_eq!(boot2.user.id, boot.user.id);

    let imported = cli
        .import_user(ImportUserRequest {
            realm_id: "member".to_owned(),
            kind: UserKind::Member,
            public_id: Some("M888888".to_owned()),
            identities: vec![
                (IdentityType::Email, "hr-emp@example.com".to_owned(), true),
                (IdentityType::Phone, "+8613600001111".to_owned(), true),
            ],
            initial_password: Some(SecretString::from("InitPass#2026".to_owned())),
            is_must_rotate: true,
            display_name: Some("HR 导入".to_owned()),
            preferred_locale: Some("zh-CN".to_owned()),
            timezone: Some("Asia/Shanghai".to_owned()),
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("import user");
    assert_eq!(imported.public_id, "M888888");

    let login_must_rotate = h
        .service
        .login_with_password(crate::identity::types::PasswordLoginRequest {
            realm_id: "member".to_owned(),
            identity_type: IdentityType::Email,
            identifier: "hr-emp@example.com".to_owned(),
            scope_override: None,
            password: SecretString::from("InitPass#2026".to_owned()),
            session: IssueSessionOptions::default(),
            risk: Default::default(),
        })
        .await
        .expect("must rotate triggers challenge");
    assert!(matches!(
        login_must_rotate,
        crate::identity::types::LoginOutcome::Challenge { .. }
    ));

    let sess = h
        .service
        .issue_session(&imported, IssueSessionOptions::default())
        .await
        .expect("issue session");
    let revoked = cli
        .revoke_user_sessions(imported.id, "cli_ops")
        .await
        .expect("revoke");
    assert_eq!(revoked, 1);
    assert!(
        h.service
            .authenticate_session(sess.raw_token.expose_secret(), Some("member"), None, None)
            .await
            .is_err()
    );

    let report = cli.dry_run_check("member").await.expect("dry run");
    assert!(report.policy_valid);
    assert!(report.active_users >= 1);
}

#[tokio::test]
async fn withdrawal_pin_and_recent_auth_window() {
    let h = TestIdentityHarness::memory();
    let (user, _) = h
        .register_email("member", "pin@example.com", "Pass#202612", true)
        .await
        .expect("register");
    let sess = h
        .login_email(
            "member",
            "pin@example.com",
            "Pass#202612",
            IssueSessionOptions::default(),
        )
        .await
        .expect("login");

    h.service
        .set_withdrawal_pin(
            user.id,
            &SecretString::from("654321".to_owned()),
            &AuditActorStamp::system(),
        )
        .await
        .expect("set pin");
    assert!(
        h.service
            .verify_withdrawal_pin(user.id, &SecretString::from("654321".to_owned()))
            .await
            .expect("verify correct pin")
    );
    assert!(
        !h.service
            .verify_withdrawal_pin(user.id, &SecretString::from("000000".to_owned()))
            .await
            .expect("verify wrong pin returns false")
    );

    assert!(
        h.service
            .require_recent_auth(sess.session.id, "member")
            .is_err()
    );
    h.service.mark_recent_auth(sess.session.id);
    assert!(
        h.service
            .require_recent_auth(sess.session.id, "member")
            .is_ok()
    );
}

#[tokio::test]
async fn expired_recent_auth_records_are_dropped() {
    let clock = SerialClock::lock().await;
    let mut cfg = default_test_config();
    let admin = cfg.policy.realms.get_mut("admin").unwrap();
    admin.sessions.as_mut().unwrap().recent_auth_ttl_secs = 1200;
    let h = TestIdentityHarness::with_store_and_config(
        Arc::new(crate::identity::store::MemoryIdentityStore::new()),
        cfg,
    );
    h.service.mark_recent_auth(1);
    clock.advance(Duration::from_secs(700));
    h.service.mark_recent_auth(2);
    assert!(
        h.service.require_recent_auth(1, "admin").is_ok(),
        "the longest realm window still needs the record"
    );
    clock.advance(Duration::from_secs(600));
    h.service.mark_recent_auth(3);
    let kept: Vec<i64> = h.service.recent_auth.lock().keys().copied().collect();
    assert!(!kept.contains(&1) && kept.len() == 2, "{kept:?}");
}

#[tokio::test]
async fn withdrawal_pin_backs_off_apart_from_login_and_clears_on_success() {
    let clock = SerialClock::lock().await;
    let mut cfg = default_test_config();
    cfg.policy.credentials.withdrawal_pin.max_failures = 3;
    let h = TestIdentityHarness::with_store_and_config(
        Arc::new(crate::identity::store::MemoryIdentityStore::new()),
        cfg,
    );
    let (email, password) = ("pin-guess@example.com", "Pass#202612");
    let (user, _) = h
        .register_email("member", email, password, true)
        .await
        .expect("register");
    let pin = |text: &str| SecretString::from(text.to_owned());
    h.service
        .set_withdrawal_pin(user.id, &pin("654321"), &AuditActorStamp::system())
        .await
        .expect("set pin");
    let verify = async |text: &str| h.service.verify_withdrawal_pin(user.id, &pin(text)).await;

    for _ in 0..3 {
        assert!(!verify("000000").await.expect("wrong pin"));
    }
    h.login_email("member", email, password, IssueSessionOptions::default())
        .await
        .expect("pin failures do not block login");
    assert!(matches!(
        verify("654321").await,
        Err(IdentityError::RateLimited { .. })
    ));
    clock.advance(Duration::from_secs(3));
    assert!(verify("654321").await.expect("backoff elapsed"));
    assert!(!verify("000000").await.expect("wrong pin"));
    assert!(verify("654321").await.expect("success cleared failures"));
}

#[test]
fn normalize_public_id_and_config_validation() {
    let email = normalize_identifier(&IdentityType::Email, " Alice@Example.COM ").unwrap();
    assert_eq!(email.key, "alice@example.com");
    let phone = normalize_identifier(&IdentityType::Phone, "+91 (987) 654-3210").unwrap();
    assert_eq!(phone.key, "+919876543210");
    assert!(validate_locale_tag("zh-CN").is_ok());
    assert!(validate_locale_tag("bad/locale").is_err());
    assert!(validate_iana_timezone("Asia/Dubai").is_ok());
    assert!(validate_iana_timezone("Not/A_Zone").is_err());

    let gen1 = RandomDigitsGenerator::new(8);
    let id1 = gen1.next_public_id("member", UserKind::Member).unwrap();
    assert_eq!(id1.len(), 8);
    let gen2 = PrefixedRandomGenerator::new("usr_");
    let id2 = gen2.next_public_id("member", UserKind::Member).unwrap();
    assert!(id2.starts_with("usr_"));
    let gen3 = SequentialGenerator::new(101_000, "E");
    assert_eq!(
        gen3.next_public_id("admin", UserKind::Staff).unwrap(),
        "E101000"
    );

    let mut bad_cfg = IdentityConfig::default();
    bad_cfg.policy.sessions.web.idle_ttl_secs = 900;
    bad_cfg.policy.sessions.web.absolute_ttl_secs = 600;
    assert!(bad_cfg.validate().is_err());

    bad_cfg.policy.sessions.web.absolute_ttl_secs = 900;
    bad_cfg.table_prefix = "bad-prefix!".to_owned();
    assert!(bad_cfg.validate().is_err());

    let mut role_mfa = IdentityConfig::default();
    role_mfa.policy.credentials.totp.required_for_roles = vec!["admin".to_owned()];
    let err = role_mfa.validate().unwrap_err().to_string();
    assert!(err.contains("required_for_roles"), "{err}");

    let mut unlimited_pin = IdentityConfig::default();
    unlimited_pin.policy.credentials.withdrawal_pin.max_failures = 0;
    assert!(unlimited_pin.validate().is_err());

    let err = IdentityError::AccountErasedRecently {
        retry_after_days: 5,
    };
    assert_eq!(err.machine_code(), "account_erased_recently");
    assert_eq!(
        IdentityError::AuthenticationUnavailable("down".to_owned()).machine_code(),
        "authentication_unavailable"
    );
}

#[cfg(feature = "seaorm")]
#[test]
fn account_backoff_exports_zero_then_counts_reaching_the_threshold() {
    const SERIES: &str = "kxed_identity_login_limit_saturation_total{limit=\"account\"}";
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::with_local_recorder(&recorder, || {
        let limiter = crate::identity::service::IdentityRateLimiter::new();
        limiter
            .check_login_attempt(None, "password", Some(7))
            .unwrap();
        assert!(handle.render().contains(&format!("{SERIES} 0")));
        for _ in 0..4 {
            limiter.record_user_failure(7);
        }
        assert!(handle.render().contains(&format!("{SERIES} 0")));
        limiter.record_user_failure(7);
        assert!(handle.render().contains(&format!("{SERIES} 1")));
    });
}
