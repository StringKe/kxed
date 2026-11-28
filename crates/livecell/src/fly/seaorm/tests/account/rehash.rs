//! 换 `password_params` 之后，旧参数的哈希在下一次成功登录时写回新参数，错误密码不改哈希。

use super::sealer::TestSealer;
use super::{fixture, source, PASSWORD, TOTP_KEY};
use crate::fly::account::{AccountError, AccountLogin, AccountService};
use crate::fly::seaorm::account::tables::user;
use crate::fly::seaorm::account::{PasswordParams, SeaOrmAccountService};
use sea_orm::{DatabaseConnection, EntityTrait};

async fn stored_hash(db: &DatabaseConnection, id: i64) -> String {
    let row = user::Entity::find_by_id(id).one(db).await.unwrap();
    row.unwrap().password_hash
}

pub(super) async fn a_login_upgrades_a_hash_with_old_parameters(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let stronger =
        SeaOrmAccountService::new(db.clone(), TestSealer::from_hex(TOTP_KEY), "kxed-fly-test")
            .await
            .unwrap()
            .with_password_params(PasswordParams::new(16, 1, 1, None).unwrap());
    let before = stored_hash(db, fixture.alice).await;
    assert!(
        before.starts_with("$argon2id$v=19$m=8,t=1,p=1$"),
        "{before}"
    );

    assert_eq!(
        stronger.login("alice", "a-wrong-password", source(1)).await,
        Err(AccountError::InvalidCredentials)
    );
    assert_eq!(stored_hash(db, fixture.alice).await, before);

    let login = stronger.login("alice", PASSWORD, source(1)).await.unwrap();
    assert!(matches!(login, AccountLogin::Authenticated(_)));
    let upgraded = stored_hash(db, fixture.alice).await;
    assert!(
        upgraded.starts_with("$argon2id$v=19$m=16,t=1,p=1$"),
        "{upgraded}"
    );

    stronger.login("alice", PASSWORD, source(1)).await.unwrap();
    assert_eq!(
        stored_hash(db, fixture.alice).await,
        upgraded,
        "a current hash is left alone"
    );
    fixture
        .accounts
        .login("alice", PASSWORD, source(1))
        .await
        .unwrap();
    let lowered = stored_hash(db, fixture.alice).await;
    assert!(
        lowered.starts_with("$argon2id$v=19$m=8,t=1,p=1$"),
        "lower parameters converge too: {lowered}"
    );
}
