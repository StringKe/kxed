use super::{
    challenge, current_code, fixture, now, recovery_code_rows, Fixture, DAVE_SECRET, PASSWORD,
};
use crate::fly::account::{AccountError, AccountService, RECOVERY_CODES};
use crate::fly::seaorm::account::{totp_code, STEP_SECONDS};
use sea_orm::DatabaseConnection;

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

/// 重新生成恢复码：未开启 TOTP 报 Conflict；错误码或恢复码被拒且不作废旧码；合法 6 位 TOTP 码原子替换全部 8 个恢复码且旧码立即失效、新码可用。
pub(super) async fn regenerate_recovery_codes_contract(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let alice = Fixture::viewer(fixture.alice);
    let dave = Fixture::viewer(fixture.dave);

    // 未开启 TOTP 时报 Conflict。
    assert_eq!(
        accounts
            .regenerate_recovery_codes(&alice, "123456")
            .await
            .unwrap_err(),
        AccountError::Conflict
    );

    // 先为 alice 绑定并确认 TOTP，拿到初始 8 个恢复码。
    let enrollment = accounts.begin_totp(&alice, PASSWORD).await.unwrap();
    let secret = decoded(&enrollment.secret);
    let step = now() / STEP_SECONDS;
    let confirm_code = totp_code(&secret, step - 1);
    accounts.confirm_totp(&alice, &confirm_code).await.unwrap();
    let initial_codes = enrollment.recovery_codes;
    assert_eq!(initial_codes.len(), RECOVERY_CODES);

    // 输错 6 位码被拒，且旧恢复码完好无损。
    let next_code = totp_code(&secret, step);
    assert_eq!(
        accounts
            .regenerate_recovery_codes(&alice, wrong_code(&next_code))
            .await
            .unwrap_err(),
        AccountError::InvalidCredentials
    );
    assert_eq!(
        recovery_code_rows(db, fixture.alice).await.len(),
        RECOVERY_CODES
    );

    // 传入旧恢复码（而非 6 位 TOTP 码）被拒，且不作废旧码。
    assert_eq!(
        accounts
            .regenerate_recovery_codes(&alice, &initial_codes[0])
            .await
            .unwrap_err(),
        AccountError::InvalidCredentials
    );
    assert_eq!(
        recovery_code_rows(db, fixture.alice).await.len(),
        RECOVERY_CODES
    );

    // 正确 6 位 TOTP 码成功重新生成 8 个新恢复码，旧码全删，且不能重放同一 6 位码。
    let regenerated = accounts
        .regenerate_recovery_codes(&alice, &next_code)
        .await
        .unwrap();
    assert_eq!(regenerated.len(), RECOVERY_CODES);
    assert_ne!(regenerated, initial_codes);
    assert_eq!(
        accounts
            .regenerate_recovery_codes(&alice, &next_code)
            .await
            .unwrap_err(),
        AccountError::InvalidCredentials
    );

    let stored = recovery_code_rows(db, fixture.alice).await;
    assert_eq!(stored.len(), RECOVERY_CODES);
    assert!(stored.iter().all(|row| !row.pending));

    // 旧恢复码不能再用于登录挑战，新恢复码可以且单次消费。
    let login = challenge(accounts, "alice").await;
    assert_eq!(
        accounts
            .challenge(&login, &initial_codes[0])
            .await
            .unwrap_err(),
        AccountError::InvalidCredentials
    );
    assert_eq!(
        accounts
            .challenge(&login, &regenerated[0])
            .await
            .unwrap()
            .subject,
        fixture.alice.to_string()
    );

    // 已开启 TOTP 的 dave 也能直接重新生成 8 个恢复码。
    let dave_codes = accounts
        .regenerate_recovery_codes(&dave, &current_code(DAVE_SECRET))
        .await
        .unwrap();
    assert_eq!(dave_codes.len(), RECOVERY_CODES);
    let dave_login = challenge(accounts, "dave").await;
    assert_eq!(
        accounts
            .challenge(&dave_login, &dave_codes[0])
            .await
            .unwrap()
            .subject,
        fixture.dave.to_string()
    );
}
