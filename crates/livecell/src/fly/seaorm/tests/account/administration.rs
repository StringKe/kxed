//! 开户校验、改显示名与改密码：重名、短密码与不合规的名字各自报错，改密码后已有会话失效、原密码作废。

use super::{fixture, source, Fixture, PASSWORD};
use crate::fly::account::{AccountError, AccountLogin, AccountService, NewAccount};
use crate::fly::seaorm::account::tables::user;
use sea_orm::{DatabaseConnection, EntityTrait};

pub(super) async fn administration(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let duplicate = NewAccount {
        username: "alice",
        display_name: "Another Alice",
        password: PASSWORD,
    };
    assert_eq!(
        accounts.create_user(duplicate).await.unwrap_err(),
        AccountError::UsernameTaken
    );
    let short = NewAccount {
        username: "erin",
        display_name: "Erin",
        password: "short",
    };
    assert_eq!(
        accounts.create_user(short).await.unwrap_err(),
        AccountError::PasswordRejected
    );
    for (username, display_name) in [("erin\nroot", "Erin"), ("erin", "Erin\u{202E}")] {
        let forged = NewAccount {
            username,
            display_name,
            password: PASSWORD,
        };
        assert_eq!(
            accounts.create_user(forged).await.unwrap_err(),
            AccountError::InvalidName
        );
    }
    assert_eq!(
        accounts.find_user_id("alice").await.unwrap(),
        Some(fixture.alice)
    );
    assert_eq!(accounts.find_user_id("erin").await.unwrap(), None);
    accounts
        .add_member_in_tenant(fixture.alice, "acme", "member")
        .await
        .unwrap();
    assert_eq!(
        accounts
            .find_role_in_tenant(fixture.alice, "acme")
            .await
            .unwrap()
            .as_deref(),
        Some("admin")
    );

    let alice = Fixture::viewer(fixture.alice);
    accounts
        .update_profile(&alice, "  Alice Admin ")
        .await
        .unwrap();
    for rejected in ["  ", "Alice\nAdmin"] {
        assert_eq!(
            accounts.update_profile(&alice, rejected).await.unwrap_err(),
            AccountError::InvalidName
        );
    }
    let profile = accounts.profile(&alice).await.unwrap();
    assert_eq!(
        (
            profile.username.as_str(),
            profile.display_name.as_str(),
            profile.totp_enabled
        ),
        ("alice", "Alice Admin", false)
    );
    assert!(
        accounts
            .profile(&Fixture::viewer(fixture.dave))
            .await
            .unwrap()
            .totp_enabled
    );

    let AccountLogin::Authenticated(before) =
        accounts.login("alice", PASSWORD, source(1)).await.unwrap()
    else {
        panic!("alice has no two-factor secret");
    };
    let replaced = "replaced-password-for-tests";
    assert_eq!(
        accounts
            .change_password(&alice, "wrong-current-password", replaced)
            .await
            .unwrap_err(),
        AccountError::InvalidCredentials
    );
    assert_eq!(
        accounts
            .change_password(&alice, PASSWORD, "short")
            .await
            .unwrap_err(),
        AccountError::PasswordRejected
    );
    accounts
        .change_password(&alice, PASSWORD, replaced)
        .await
        .unwrap();
    assert!(!accounts
        .is_session_valid(&alice, &before.security_stamp)
        .await
        .unwrap());
    assert_eq!(
        accounts
            .login("alice", PASSWORD, source(1))
            .await
            .unwrap_err(),
        AccountError::InvalidCredentials
    );
    assert!(matches!(
        accounts.login("alice", replaced, source(1)).await,
        Ok(AccountLogin::Authenticated(_))
    ));
    let rows = user::Entity::find().all(&fixture.db).await.unwrap();
    assert!(rows
        .iter()
        .all(|row| row.password_hash.starts_with("$argon2id$")
            && !row.password_hash.contains(PASSWORD)));
}
