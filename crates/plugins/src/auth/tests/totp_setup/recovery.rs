use super::super::stateful::accepting;
use super::{Account, code_of, conflict, current_code, setup, user};
use crate::auth::{
    AppCtxAuth, AuthGuard, AuthPlugin, AuthPrincipal, MemoryAuthStore, RECOVERY_CODE_COUNT,
    TwoFactorAccounts,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kxed_core::crypto::MIN_APP_KEY_BYTES;
use kxed_core::testing::PluginHarness;
use kxed_core::{CallFailure, FailureClass, GuardName, Identity, StatusCode};

/// 内部恢复码生成格式异常属于 500 `Settled` 不变式错误。
#[test]
fn a_malformed_generated_recovery_code_is_a_settled_invariant() {
    assert!(
        crate::auth::two_factor::setup::generated_hash(&crate::auth::recovery_codes(1).unwrap()[0])
            .is_ok()
    );
    let error = crate::auth::two_factor::setup::generated_hash("not-a-recovery-code").unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.class(), FailureClass::Settled);
}

#[tokio::test]
async fn regenerating_replaces_every_recovery_code_and_disabling_clears_them() {
    let accounts = Account::default();
    let (totp, alice) = (setup(&accounts), user("7"));
    assert_eq!(
        code_of(totp.regenerate_recovery_codes(&alice).await),
        conflict("totp_disabled_conflict")
    );
    let enrollment = totp.begin(&alice, "Acme", "alice").await.unwrap();
    let code = current_code(&enrollment.secret);
    let first = totp
        .confirm(&alice, &enrollment.setup, &code)
        .await
        .unwrap();
    let second = totp.regenerate_recovery_codes(&alice).await.unwrap();
    assert_eq!(second.len(), RECOVERY_CODE_COUNT);
    assert!(
        !accounts
            .consume_recovery_code("7", &first[0])
            .await
            .unwrap(),
        "old codes are void"
    );
    assert!(
        accounts
            .consume_recovery_code("7", &second[0])
            .await
            .unwrap()
    );

    totp.disable(&alice).await.unwrap();
    assert!(accounts.totp("7").await.unwrap().is_none());
    assert!(
        !accounts
            .consume_recovery_code("7", &second[1])
            .await
            .unwrap()
    );
    totp.begin(&alice, "Acme", "alice").await.unwrap();
}

/// 具名 guard 通过 `ctx` 获取的两步登录与 TOTP 管理按该 guard 隔离身份与挑战签名；未登记存储时返回 500 `auth_store_not_registered`。
#[tokio::test]
async fn ctx_entries_of_a_named_guard_work_for_that_guard_only() {
    let store = || MemoryAuthStore::new(16).unwrap();
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(store(), accepting());
    let plugin = AuthPlugin::new()
        .with_store(store(), accepting())
        .guard(admin);
    let mut running = PluginHarness::new()
        .config_override("audit.actor_id_type", "varchar")
        .config_override(
            "app.key",
            STANDARD.encode(std::array::from_fn::<u8, MIN_APP_KEY_BYTES, _>(|i| {
                1u8.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
            })),
        )
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    let ctx = running.app().clone();
    let accounts = Account::default();
    let totp = ctx.totp_setup_of("admin", accounts.clone()).unwrap();
    assert_eq!(
        code_of(totp.begin(&user("7"), "Acme", "alice").await).0,
        StatusCode::UNAUTHORIZED
    );
    let staff = Identity::new(GuardName::new("admin").unwrap(), "7", "token").unwrap();
    let enrollment = totp.begin(&staff, "Acme", "alice").await.unwrap();
    let code = current_code(&enrollment.secret);
    let codes = totp
        .confirm(&staff, &enrollment.setup, &code)
        .await
        .unwrap();

    let admin_login = ctx.two_factor_login_of("admin").unwrap();
    let challenge = admin_login.challenge(&AuthPrincipal::new("7")).unwrap();
    let default_login = ctx.two_factor_login().unwrap();
    assert_eq!(
        code_of(default_login.open(&challenge)).1.as_deref(),
        Some("invalid_login_challenge")
    );
    let pending = admin_login.open(&challenge).unwrap();
    pending.verify(&accounts, &codes[0]).await.unwrap();
    for error in [
        ctx.two_factor_login_of("missing").map(drop).unwrap_err(),
        ctx.totp_setup_of("missing", accounts.clone())
            .map(drop)
            .unwrap_err(),
    ] {
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(error.code(), Some("auth_store_not_registered"));
    }
    running.shutdown().await.unwrap();
}
