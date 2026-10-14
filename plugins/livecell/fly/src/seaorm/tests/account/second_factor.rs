use super::{challenge, current_code, fixture, now, Fixture, DAVE_SECRET, PASSWORD};
use crate::account::AccountService;
use crate::seaorm::account::STEP_SECONDS;
use sea_orm::DatabaseConnection;

/// JSON 两步登录读写的就是网页登录用的同一组列：戳与签发时一致，step 只能前进，恢复码只能用一次。
pub(super) async fn storage_for_json_login(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let dave = fixture.dave.to_string();
    let signed = challenge(accounts, "dave").await.principal.security_stamp;
    assert_eq!(accounts.security_stamp(&dave).await.unwrap(), Some(signed));
    let enrolled = accounts.enrolled_totp(&dave).await.unwrap().unwrap();
    assert_eq!(enrolled.secret, DAVE_SECRET);
    let step = now().div_euclid(STEP_SECONDS);
    assert!(accounts.advance_totp_step(&dave, step).await.unwrap());
    assert!(!accounts.advance_totp_step(&dave, step).await.unwrap());
    assert!(!accounts.advance_totp_step(&dave, step - 1).await.unwrap());
    let enrolled = accounts.enrolled_totp(&dave).await.unwrap().unwrap();
    assert_eq!(enrolled.last_step, step);

    let alice = fixture.alice.to_string();
    assert!(accounts.enrolled_totp(&alice).await.unwrap().is_none());
    let viewer = Fixture::viewer(fixture.alice);
    let enrollment = accounts.begin_totp(&viewer, PASSWORD).await.unwrap();
    let secret = data_encoding::BASE32_NOPAD
        .decode(enrollment.secret.as_bytes())
        .unwrap();
    accounts
        .confirm_totp(&viewer, &current_code(&secret))
        .await
        .unwrap();
    let code = &enrollment.recovery_codes[0];
    assert!(accounts.consume_recovery_code(&alice, code).await.unwrap());
    assert!(!accounts.consume_recovery_code(&alice, code).await.unwrap());
    assert!(!accounts
        .consume_recovery_code(&alice, "000000")
        .await
        .unwrap());

    for unknown in ["999999", "not-an-id"] {
        assert_eq!(accounts.security_stamp(unknown).await.unwrap(), None);
        assert!(accounts.enrolled_totp(unknown).await.unwrap().is_none());
        assert!(!accounts.advance_totp_step(unknown, step + 1).await.unwrap());
        assert!(!accounts.consume_recovery_code(unknown, code).await.unwrap());
    }
    accounts.set_disabled(fixture.dave, true).await.unwrap();
    assert_eq!(accounts.security_stamp(&dave).await.unwrap(), None);
}
