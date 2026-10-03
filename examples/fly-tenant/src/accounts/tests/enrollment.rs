//! TOTP 启用：待启用的密钥有期限，确认码与第二因素共用失败计数。

use super::{block_on, current_code, fixture, PASSWORD};
use crate::accounts::MAX_FAILURES;
use crate::db;
use kxed::plugins::livecell::fly::account::{AccountError, AccountService};
use kxed::plugins::livecell::Viewer;

fn decoded(secret: &str) -> Vec<u8> {
    data_encoding::BASE32_NOPAD
        .decode(secret.as_bytes())
        .unwrap()
}

#[test]
fn an_expired_enrollment_is_discarded_and_can_be_started_again() {
    block_on(async {
        let (accounts, database) = fixture().await;
        let alice = Viewer::authenticated("1001");
        let stale = accounts.begin_totp(&alice, PASSWORD).await.unwrap();
        db::execute(
            &database,
            "UPDATE fly_users SET totp_pending_expires = ? WHERE id = 1001",
            vec![(db::now() - 1).into()],
        )
        .await
        .unwrap();
        assert_eq!(
            accounts
                .confirm_totp(&alice, &current_code(&decoded(&stale.secret)))
                .await
                .unwrap_err(),
            AccountError::Conflict
        );
        let pending = db::one(
            &database,
            "SELECT COUNT(*) AS codes FROM fly_recovery_codes WHERE user_id = 1001 AND pending = 1",
            vec![],
        )
        .await
        .unwrap()
        .unwrap()
        .try_get::<i64>("", "codes")
        .unwrap();
        assert_eq!(pending, 0);

        let fresh = accounts.begin_totp(&alice, PASSWORD).await.unwrap();
        accounts
            .confirm_totp(&alice, &current_code(&decoded(&fresh.secret)))
            .await
            .unwrap();
    });
}

#[test]
fn wrong_confirmation_codes_are_rate_limited() {
    block_on(async {
        let (accounts, _) = fixture().await;
        let alice = Viewer::authenticated("1001");
        let enrollment = accounts.begin_totp(&alice, PASSWORD).await.unwrap();
        let right = current_code(&decoded(&enrollment.secret));
        let wrong = if right == "000000" {
            "111111"
        } else {
            "000000"
        };
        for _ in 0..MAX_FAILURES {
            assert_eq!(
                accounts.confirm_totp(&alice, wrong).await.unwrap_err(),
                AccountError::InvalidCredentials
            );
        }
        assert_eq!(
            accounts.confirm_totp(&alice, &right).await.unwrap_err(),
            AccountError::RateLimited
        );
    });
}
