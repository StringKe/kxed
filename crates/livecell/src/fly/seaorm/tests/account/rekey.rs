//! 轮换 TOTP 加密密钥后的批量重加密：没登录过的账户与进行中的启用在删掉旧 key 后仍然可用。

use super::sealer::TestSealer;
use super::{challenge, current_code, fixture, Fixture, DAVE_SECRET, PASSWORD};
use crate::fly::account::{AccountError, AccountService, TotpRekey};
use crate::fly::seaorm::account::tables::user;
use crate::fly::seaorm::account::{PasswordParams, SeaOrmAccountService};
use sea_orm::{DatabaseConnection, EntityTrait};

/// 与 `TOTP_KEY` 相同的 32 字节：fixture 用它加密已存密钥。
fn old_key() -> [u8; 32] {
    std::array::from_fn(|index| index as u8)
}

const NEW_KEY: [u8; 32] = [7; 32];
const FOREIGN_KEY: [u8; 32] = [9; 32];

async fn service(db: &DatabaseConnection, key: TestSealer) -> SeaOrmAccountService {
    let params = PasswordParams::new(8, 1, 1, None).unwrap();
    SeaOrmAccountService::new(db.clone(), key, "kxed-fly-test")
        .await
        .unwrap()
        .with_password_params(params)
}

async fn stored_secret(db: &DatabaseConnection, id: i64) -> Option<String> {
    let row = user::Entity::find_by_id(id).one(db).await.unwrap();
    row.unwrap().totp_secret
}

pub(super) async fn rekey_moves_old_secrets_to_the_new_key(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let alice = Fixture::viewer(fixture.alice);
    let enrollment = fixture.accounts.begin_totp(&alice, PASSWORD).await.unwrap();
    service(db, TestSealer::new(FOREIGN_KEY))
        .await
        .import_totp(fixture.carol, b"sealed-by-a-lost-key")
        .await
        .unwrap();
    let lost = stored_secret(db, fixture.carol).await;

    let rotated = service(db, TestSealer::new(NEW_KEY).with_previous(old_key())).await;
    let first = rotated.rekey_totp().await.unwrap();
    assert_eq!(
        first,
        TotpRekey {
            rekeyed: 2,
            unreadable: 1
        },
        "dave's secret and alice's pending enrollment move, carol's cannot"
    );
    let again = rotated.rekey_totp().await.unwrap();
    assert_eq!(
        again,
        TotpRekey {
            rekeyed: 0,
            unreadable: 1
        }
    );
    assert_eq!(stored_secret(db, fixture.carol).await, lost);

    let removed = service(db, TestSealer::new(old_key())).await;
    let stale = challenge(&removed, "dave").await;
    let code = current_code(DAVE_SECRET);
    assert_eq!(
        removed.challenge(&stale, &code).await.unwrap_err(),
        AccountError::Unavailable,
        "the old key alone no longer opens the resealed secret"
    );
    let current = service(db, TestSealer::new(NEW_KEY)).await;
    let fresh = challenge(&current, "dave").await;
    assert_eq!(
        current.challenge(&fresh, &code).await.unwrap().subject,
        fixture.dave.to_string()
    );
    let pending = data_encoding::BASE32_NOPAD
        .decode(enrollment.secret.as_bytes())
        .unwrap();
    current
        .confirm_totp(&alice, &current_code(&pending))
        .await
        .unwrap();
    assert!(current.profile(&alice).await.unwrap().totp_enabled);
}
