use super::{fixture, Fixture, PASSWORD};
use crate::fly::account::{
    decode_totp_secret, AccountError, AccountLogin, ManagerGuard, NewAccount, SharedAccountService,
};
use sea_orm::DatabaseConnection;

/// 宿主只持有擦除后的 service：经 `admin()` 的写入与具体类型上的方法是同一套实现。
pub(super) async fn through_the_shared_service(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let shared = SharedAccountService::new(fixture.accounts);
    let admin = shared
        .admin_ref()
        .expect("SeaOrmAccountService provides admin operations");
    assert_eq!(admin.create_tenant("initech", "Initech").await, Ok(true));
    assert_eq!(admin.create_tenant("initech", "Renamed").await, Ok(false));
    let account = NewAccount {
        username: "erin",
        display_name: "Erin",
        password: PASSWORD,
    };
    let erin = admin.create_user(account).await.unwrap();
    assert_eq!(admin.find_user_id("erin").await.unwrap(), Some(erin));
    assert_eq!(
        admin.find_tenant("initech").await.unwrap().unwrap().name,
        "Initech"
    );
    assert_eq!(admin.find_tenant("initechh").await.unwrap(), None);
    assert!(admin.min_password_chars() > "short".len());
    assert_eq!(
        admin.add_member_in_tenant(erin, "initech", "admin").await,
        Ok(true)
    );
    assert_eq!(
        admin
            .find_role_in_tenant(erin, "initech")
            .await
            .unwrap()
            .as_deref(),
        Some("admin")
    );
    // 再加一次不改角色并返回 false，改角色只走 update_member：最后一个管理员不被降级也不被移出，`ALLOW_NONE` 时有意放行；改成原角色也算成功。
    assert_eq!(
        admin.add_member_in_tenant(erin, "initech", "member").await,
        Ok(false)
    );
    assert_eq!(
        admin
            .find_role_in_tenant(erin, "initech")
            .await
            .unwrap()
            .as_deref(),
        Some("admin")
    );
    let keep = ManagerGuard::keep(&["admin"]).unwrap();
    assert_eq!(
        admin
            .update_member_in_tenant(erin, "initech", "member", keep)
            .await,
        Err(AccountError::LastManager)
    );
    assert_eq!(
        admin.remove_member_in_tenant(erin, "initech", keep).await,
        Err(AccountError::LastManager)
    );
    assert_eq!(
        admin
            .find_role_in_tenant(erin, "initech")
            .await
            .unwrap()
            .as_deref(),
        Some("admin")
    );
    for role in ["member", "member"] {
        let changed =
            admin.update_member_in_tenant(erin, "initech", role, ManagerGuard::ALLOW_NONE);
        assert_eq!(changed.await, Ok(()));
        assert_eq!(
            admin
                .find_role_in_tenant(erin, "initech")
                .await
                .unwrap()
                .as_deref(),
            Some(role)
        );
    }
    assert_eq!(
        admin
            .update_member_in_tenant(erin, "globex", "admin", ManagerGuard::ALLOW_NONE)
            .await,
        Err(AccountError::NotMember)
    );
    assert_eq!(
        admin.find_role_in_tenant(erin, "globex").await.unwrap(),
        None
    );
    // 租户 id、租户名与成员角色和账户名同一口径：空串、超长与控制字符都不写库。
    let too_long = "a".repeat(81);
    for rejected in ["", too_long.as_str(), "x\n1  root", "rtl\u{202E}txt"] {
        for (id, name) in [(rejected, "Umbrella"), ("umbrella", rejected)] {
            assert_eq!(
                admin.create_tenant(id, name).await,
                Err(AccountError::InvalidName),
                "{id:?} {name:?}"
            );
        }
        for changed in [
            admin
                .add_member_in_tenant(erin, "initech", rejected)
                .await
                .map(drop),
            admin
                .add_member_in_tenant(erin, rejected, "member")
                .await
                .map(drop),
            admin
                .update_member_in_tenant(erin, "initech", rejected, ManagerGuard::ALLOW_NONE)
                .await,
            admin
                .provision_tenant("umbrella", "Umbrella", erin, rejected)
                .await
                .map(drop),
        ] {
            assert_eq!(changed, Err(AccountError::InvalidName), "{rejected:?}");
        }
    }
    // 租户 id 还要能作一个路径段；同样的文本作租户名与角色不受这条限制。
    for id in ["a/b", ".", ".."] {
        assert_eq!(
            admin.create_tenant(id, "Umbrella").await,
            Err(AccountError::InvalidName),
            "{id:?}"
        );
        assert_eq!(
            admin.add_member_in_tenant(erin, id, "member").await,
            Err(AccountError::InvalidName),
            "{id:?}"
        );
        assert_eq!(admin.find_tenant(id).await.unwrap(), None, "{id:?}");
    }
    assert_eq!(admin.find_tenant("umbrella").await.unwrap(), None);
    assert_eq!(
        admin
            .find_role_in_tenant(erin, "initech")
            .await
            .unwrap()
            .as_deref(),
        Some("member")
    );
    // 写错的租户与已经移出的成员都是不是成员，没有删掉任何行。
    let remove = |tenant| admin.remove_member_in_tenant(erin, tenant, ManagerGuard::ALLOW_NONE);
    assert_eq!(remove("initehc").await, Err(AccountError::NotMember));
    assert_eq!(remove("initech").await, Ok(()));
    assert_eq!(
        admin.find_role_in_tenant(erin, "initech").await.unwrap(),
        None
    );
    assert_eq!(remove("initech").await, Err(AccountError::NotMember));
    // 开通租户：租户与第一个成员一起建成；租户已存在时什么都不改。
    let opened = admin.provision_tenant("umbrella", "Umbrella", erin, "admin");
    assert_eq!(opened.await, Ok(true));
    assert_eq!(
        admin
            .find_role_in_tenant(erin, "umbrella")
            .await
            .unwrap()
            .as_deref(),
        Some("admin")
    );
    let again = admin.provision_tenant("umbrella", "Renamed", fixture.alice, "admin");
    assert_eq!(again.await, Ok(false));
    assert_eq!(
        admin.find_tenant("umbrella").await.unwrap().unwrap().name,
        "Umbrella"
    );
    assert_eq!(
        admin
            .find_role_in_tenant(fixture.alice, "umbrella")
            .await
            .unwrap(),
        None
    );
    // 查到账户之后它被删除：成员表没有外键，事务里核对账户行，返回 NotFound 且租户一并回滚，同一个 id 之后还能开通。
    let gone = NewAccount {
        username: "frank",
        display_name: "Frank",
        password: PASSWORD,
    };
    let frank = admin.create_user(gone).await.unwrap();
    admin.delete_user(frank).await.unwrap();
    let orphan = admin.provision_tenant("hooli", "Hooli", frank, "admin");
    assert_eq!(orphan.await, Err(AccountError::NotFound));
    assert_eq!(admin.find_tenant("hooli").await.unwrap(), None);
    let retried = admin.provision_tenant("hooli", "Hooli", erin, "admin");
    assert_eq!(retried.await, Ok(true));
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
    let admin = shared.admin_ref().unwrap();
    let viewer = Fixture::viewer(alice);
    let AccountLogin::Authenticated(before) = shared.login("alice", PASSWORD, None).await.unwrap()
    else {
        panic!("alice has no two-factor secret");
    };
    assert_eq!(
        admin.set_password(alice, "short").await,
        Err(AccountError::PasswordRejected)
    );
    assert_eq!(
        admin.set_password(i64::MAX, RESET).await,
        Err(AccountError::NotFound)
    );
    assert!(shared
        .is_session_valid(&viewer, &before.security_stamp)
        .await
        .unwrap());
    admin.set_password(alice, RESET).await.unwrap();
    assert!(!shared
        .is_session_valid(&viewer, &before.security_stamp)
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
