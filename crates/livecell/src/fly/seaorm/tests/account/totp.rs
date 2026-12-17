use super::{
    challenge, current_code, find_user_row, fixture, now, recovery_code_rows, test_tables, Fixture,
    DAVE_SECRET, PASSWORD,
};
use crate::fly::account::{AccountError, AccountLogin, AccountService};
use crate::fly::seaorm::account::tables::UserCol;
use crate::fly::seaorm::account::MAX_CHALLENGE_FAILURES;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DatabaseConnection};

fn decoded(secret: &str) -> Vec<u8> {
    data_encoding::BASE32_NOPAD
        .decode(secret.as_bytes())
        .unwrap()
}

fn wrong_code(right: &str) -> &'static str {
    if right == "000000" {
        "111111"
    } else {
        "000000"
    }
}

/// 同一个 TOTP 码换一个新挑战也只能用一次；落库的密钥是密文。
pub(super) async fn codes_are_single_use(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let stored = find_user_row(db, fixture.dave).await;
    let sealed = stored.totp_secret.unwrap();
    assert!(!sealed.contains(&const_hex::encode(DAVE_SECRET)));
    let code = current_code(DAVE_SECRET);
    let first = challenge(accounts, "dave").await;
    assert_eq!(
        accounts.challenge(&first, &code).await.unwrap().subject,
        fixture.dave.to_string()
    );
    let second = challenge(accounts, "dave").await;
    assert_eq!(
        accounts.challenge(&second, &code).await.unwrap_err(),
        AccountError::InvalidCredentials
    );
}

pub(super) async fn recovery_codes_and_stamp_rotation(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let AccountLogin::Authenticated(before) = accounts
        .login("alice", PASSWORD, super::source(1))
        .await
        .unwrap()
    else {
        panic!("alice has no two-factor secret yet");
    };
    let alice = Fixture::viewer(fixture.alice);
    let enrollment = accounts.begin_totp(&alice, PASSWORD).await.unwrap();
    assert!(enrollment
        .uri
        .starts_with("otpauth://totp/kxed-fly-test:alice?secret="));
    assert_eq!(
        accounts
            .begin_totp(&alice, "wrong-password-here")
            .await
            .err(),
        Some(AccountError::InvalidCredentials)
    );
    let secret = decoded(&enrollment.secret);
    accounts
        .confirm_totp(&alice, &current_code(&secret))
        .await
        .unwrap();
    assert!(!accounts
        .is_session_valid(&alice, &before.security_stamp)
        .await
        .unwrap());
    assert_eq!(
        accounts.begin_totp(&alice, PASSWORD).await.err(),
        Some(AccountError::Conflict)
    );
    let stored = recovery_code_rows(db, fixture.alice).await;
    assert_eq!(stored.len(), enrollment.recovery_codes.len());
    assert!(stored.iter().all(|row| !row.pending
        && enrollment
            .recovery_codes
            .iter()
            .all(|code| !row.code_hash.contains(&code.replace('-', "")))));

    let recovery = &enrollment.recovery_codes[0];
    let first = challenge(accounts, "alice").await;
    assert_eq!(
        accounts.challenge(&first, recovery).await.unwrap().subject,
        fixture.alice.to_string()
    );
    let second = challenge(accounts, "alice").await;
    assert_eq!(
        accounts.challenge(&second, recovery).await.unwrap_err(),
        AccountError::InvalidCredentials
    );
    let upper = enrollment.recovery_codes[1].to_uppercase();
    assert_eq!(
        accounts.challenge(&second, &upper).await.unwrap().subject,
        fixture.alice.to_string()
    );
}

pub(super) async fn expired_enrollment(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let alice = Fixture::viewer(fixture.alice);
    let stale = accounts.begin_totp(&alice, PASSWORD).await.unwrap();
    let mut expire = Query::update();
    expire
        .table(test_tables().users_iden())
        .value(UserCol::TotpPendingExpires, now() - 1)
        .and_where(Expr::col(UserCol::Id).eq(fixture.alice));
    db.execute(&expire).await.unwrap();
    assert_eq!(
        accounts
            .confirm_totp(&alice, &current_code(&decoded(&stale.secret)))
            .await
            .unwrap_err(),
        AccountError::Conflict
    );
    let pending = recovery_code_rows(db, fixture.alice).await.len();
    assert_eq!(pending, 0);
    let fresh = accounts.begin_totp(&alice, PASSWORD).await.unwrap();
    accounts
        .confirm_totp(&alice, &current_code(&decoded(&fresh.secret)))
        .await
        .unwrap();
    assert!(accounts.profile(&alice).await.unwrap().totp_enabled);
}

/// 确认码与两步验证共用失败计数，6 位码不能无限次猜。
pub(super) async fn confirmation_rate_limit(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let alice = Fixture::viewer(fixture.alice);
    let enrollment = accounts.begin_totp(&alice, PASSWORD).await.unwrap();
    let right = current_code(&decoded(&enrollment.secret));
    for _ in 0..MAX_CHALLENGE_FAILURES {
        assert_eq!(
            accounts
                .confirm_totp(&alice, wrong_code(&right))
                .await
                .unwrap_err(),
            AccountError::InvalidCredentials
        );
    }
    assert_eq!(
        accounts.confirm_totp(&alice, &right).await.unwrap_err(),
        AccountError::RateLimited
    );
}

/// 停用要密码加一个有效码，成功后换安全戳并清掉恢复码。
pub(super) async fn disable_requires_a_code(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let dave = Fixture::viewer(fixture.dave);
    let challenged = challenge(accounts, "dave").await;
    let code = current_code(DAVE_SECRET);
    assert_eq!(
        accounts
            .disable_totp(&dave, PASSWORD, "12345678")
            .await
            .unwrap_err(),
        AccountError::InvalidCredentials
    );
    accounts.disable_totp(&dave, PASSWORD, &code).await.unwrap();
    assert!(!accounts.profile(&dave).await.unwrap().totp_enabled);
    assert!(!accounts
        .is_session_valid(&dave, &challenged.security_stamp)
        .await
        .unwrap());
    assert_eq!(
        accounts.challenge(&challenged, &code).await.unwrap_err(),
        AccountError::Denied
    );
    assert!(matches!(
        accounts.login("dave", PASSWORD, super::source(1)).await,
        Ok(AccountLogin::Authenticated(_))
    ));
    assert_eq!(
        accounts
            .disable_totp(&dave, PASSWORD, &code)
            .await
            .unwrap_err(),
        AccountError::Conflict
    );
}

/// 每次带正确密码会清零复核计数，停用时的验证码仍计入登录两步验证的同一份失败计数。
pub(super) async fn disable_rate_limit(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let dave = Fixture::viewer(fixture.dave);
    let right = current_code(DAVE_SECRET);
    for _ in 0..MAX_CHALLENGE_FAILURES {
        assert_eq!(
            accounts
                .disable_totp(&dave, PASSWORD, wrong_code(&right))
                .await
                .unwrap_err(),
            AccountError::InvalidCredentials
        );
    }
    assert_eq!(
        accounts
            .disable_totp(&dave, PASSWORD, &right)
            .await
            .unwrap_err(),
        AccountError::RateLimited
    );
    let challenged = challenge(accounts, "dave").await;
    assert_eq!(
        accounts.challenge(&challenged, &right).await.unwrap_err(),
        AccountError::RateLimited
    );
    assert!(accounts.profile(&dave).await.unwrap().totp_enabled);
}

/// 即使安全戳尚未轮换（例如直接写库停用或并发停用），停用状态本身立即在会话、成员、两步验证与资料改密全链路拦截。
pub(super) async fn disabled_accounts_are_blocked_even_with_unchanged_stamps(
    db: &DatabaseConnection,
) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let alice = Fixture::viewer(fixture.alice).with_tenant("acme");
    let dave = Fixture::viewer(fixture.dave).with_tenant("acme");
    let AccountLogin::Authenticated(alice_session) = accounts
        .login("alice", PASSWORD, super::source(1))
        .await
        .unwrap()
    else {
        panic!("alice has no totp yet");
    };
    let pending = accounts.begin_totp(&alice, PASSWORD).await.unwrap();
    let dave_challenge = challenge(accounts, "dave").await;

    let mut disable = Query::update();
    disable
        .table(test_tables().users_iden())
        .value(UserCol::Disabled, true)
        .and_where(Expr::col(UserCol::Id).is_in([fixture.alice, fixture.dave]));
    db.execute(&disable).await.unwrap();

    assert!(!accounts
        .is_session_valid(&alice, &alice_session.security_stamp)
        .await
        .unwrap());
    assert!(!accounts.allows("admin", &alice, "/admin").await.unwrap());
    assert!(!accounts.allows("admin", &dave, "/admin").await.unwrap());
    assert_eq!(
        accounts
            .challenge(&dave_challenge, &current_code(DAVE_SECRET))
            .await,
        Err(AccountError::Denied)
    );
    assert_eq!(
        accounts
            .change_password(&alice, PASSWORD, "another-valid-pass")
            .await,
        Err(AccountError::Denied)
    );
    assert_eq!(
        accounts.begin_totp(&alice, PASSWORD).await.err(),
        Some(AccountError::Denied)
    );
    assert_eq!(
        accounts
            .confirm_totp(&alice, &current_code(&decoded(&pending.secret)))
            .await,
        Err(AccountError::Denied)
    );
    assert_eq!(
        accounts
            .disable_totp(&dave, PASSWORD, &current_code(DAVE_SECRET))
            .await,
        Err(AccountError::Denied)
    );
    assert_eq!(
        accounts.profile(&alice).await.err(),
        Some(AccountError::Denied)
    );
    assert_eq!(
        accounts.update_profile(&alice, "Alice Renamed").await,
        Err(AccountError::Denied)
    );
    assert_eq!(
        accounts.select_tenant(&alice, "acme").await,
        Err(AccountError::Denied)
    );
    assert_eq!(
        accounts.confirm_password(&alice, PASSWORD).await,
        Err(AccountError::Denied)
    );
}

/// 强制首次改密与强制 TOTP 发起的 SQL 层前置条件门禁：非 `must_change_password` 必须被拒，成功后原子清零标记并轮换安全戳；已启用 TOTP 再次发起返回 `Conflict`。
pub(super) async fn forced_password_change_and_forced_totp_enforce_preconditions(
    db: &DatabaseConnection,
) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let alice = Fixture::viewer(fixture.alice);
    let dave = Fixture::viewer(fixture.dave);

    // 非 must_change_password 状态调用必须返回 Denied
    assert_eq!(
        accounts
            .complete_forced_password_change(&alice, "Forced-Password-Denied-123!")
            .await,
        Err(AccountError::Denied)
    );

    // 置位 must_change_password = true 后允许无旧密码完成首次改密，并轮换安全戳
    let stamp_before = find_user_row(db, fixture.alice).await.stamp;
    let tables = test_tables();
    let mut flag = Query::update();
    flag.table(tables.users_iden())
        .value(UserCol::MustChangePassword, true)
        .and_where(Expr::col(UserCol::Id).eq(fixture.alice));
    db.execute(&flag).await.unwrap();

    assert_eq!(
        accounts
            .complete_forced_password_change(&alice, "short")
            .await,
        Err(AccountError::PasswordRejected)
    );
    accounts
        .complete_forced_password_change(&alice, "First-Login-New-Pass-2026!")
        .await
        .unwrap();
    let after = find_user_row(db, fixture.alice).await;
    assert!(!after.must_change_password);
    assert_ne!(after.stamp, stamp_before);

    // 第二次再调用必须拒绝
    assert_eq!(
        accounts
            .complete_forced_password_change(&alice, "Another-New-Pass-2026!")
            .await,
        Err(AccountError::Denied)
    );

    // begin_forced_totp 对未启用用户成功、对已启用用户返回 Conflict
    let pending = accounts.begin_forced_totp(&alice).await.unwrap();
    assert!(!pending.secret.is_empty());
    assert_eq!(
        accounts.begin_forced_totp(&dave).await.err(),
        Some(AccountError::Conflict)
    );
}
