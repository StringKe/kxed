use super::{fixture, Fixture, PASSWORD};
use crate::account::{
    decode_totp_secret, AccountError, AccountLogin, NewAccount, SharedAccountService,
};
use sea_orm::DatabaseConnection;

/// 宿主只持有擦除后的 service：经 `admin()` 的写入与具体类型上的方法是同一套实现。
pub(super) async fn through_the_shared_service(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let shared = SharedAccountService::new(fixture.accounts);
    let admin = shared
        .admin()
        .expect("SeaOrmAccountService provides admin operations");
    admin.create_tenant("initech", "Initech").await.unwrap();
    let account = NewAccount {
        username: "erin",
        display_name: "Erin",
        password: PASSWORD,
    };
    let erin = admin.create_user(account).await.unwrap();
    assert_eq!(admin.find_user("erin").await.unwrap(), Some(erin));
    assert_eq!(
        admin.find_tenant("initech").await.unwrap().unwrap().name,
        "Initech"
    );
    assert_eq!(admin.find_tenant("initechh").await.unwrap(), None);
    assert!(admin.min_password_chars() > "short".len());
    admin.add_member(erin, "initech", "admin").await.unwrap();
    assert_eq!(
        admin.role(erin, "initech").await.unwrap().as_deref(),
        Some("admin")
    );
    // 再加一次不改角色，改角色只走 set_role；改成原角色也算成功。
    admin.add_member(erin, "initech", "member").await.unwrap();
    assert_eq!(
        admin.role(erin, "initech").await.unwrap().as_deref(),
        Some("admin")
    );
    for role in ["member", "member"] {
        admin.set_role(erin, "initech", role).await.unwrap();
        assert_eq!(
            admin.role(erin, "initech").await.unwrap().as_deref(),
            Some(role)
        );
    }
    assert_eq!(
        admin.set_role(erin, "globex", "admin").await,
        Err(AccountError::Denied)
    );
    assert_eq!(admin.role(erin, "globex").await.unwrap(), None);
    // 写错的租户与已经移出的成员都如实报告没有删掉任何行。
    assert_eq!(admin.remove_member(erin, "initehc").await, Ok(false));
    assert_eq!(admin.remove_member(erin, "initech").await, Ok(true));
    assert_eq!(admin.role(erin, "initech").await.unwrap(), None);
    assert_eq!(admin.remove_member(erin, "initech").await, Ok(false));
    let secret = decode_totp_secret("mzxw 6ytb oi======").expect("RFC 4648 base32");
    assert_eq!(secret, b"foobar");
    assert_eq!(decode_totp_secret("not base32!"), None);
    admin.import_totp(erin, &secret).await.unwrap();
    let viewer = Fixture::viewer(erin);
    assert!(shared.profile(&viewer).await.unwrap().totp_enabled);
    reset_password(&shared, fixture.alice).await;
}

/// 管理员重置不需要当前密码：旧密码与旧安全戳随之失效，新密码可以登录。
async fn reset_password(shared: &SharedAccountService, alice: i64) {
    const RESET: &str = "reset-password-for-unit-tests";
    let admin = shared.admin().unwrap();
    let viewer = Fixture::viewer(alice);
    let AccountLogin::Authenticated(before) = shared.login("alice", PASSWORD, None).await.unwrap()
    else {
        panic!("alice has no second factor");
    };
    assert_eq!(
        admin.set_password(alice, "short").await,
        Err(AccountError::PasswordRejected)
    );
    assert_eq!(
        admin.set_password(i64::MAX, RESET).await,
        Err(AccountError::Denied)
    );
    assert!(shared
        .session_valid(&viewer, &before.security_stamp)
        .await
        .unwrap());
    admin.set_password(alice, RESET).await.unwrap();
    assert!(!shared
        .session_valid(&viewer, &before.security_stamp)
        .await
        .unwrap());
    assert_eq!(
        shared.login("alice", PASSWORD, None).await,
        Err(AccountError::InvalidCredentials)
    );
    assert!(matches!(
        shared.login("alice", RESET, None).await,
        Ok(AccountLogin::Authenticated(_))
    ));
}
