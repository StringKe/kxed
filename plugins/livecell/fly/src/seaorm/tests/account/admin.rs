use super::{fixture, Fixture, PASSWORD};
use crate::account::{decode_totp_secret, NewAccount, SharedAccountService};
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
    admin.add_member(erin, "initech", "admin").await.unwrap();
    assert_eq!(
        admin.role(erin, "initech").await.unwrap().as_deref(),
        Some("admin")
    );
    admin.remove_member(erin, "initech").await.unwrap();
    assert_eq!(admin.role(erin, "initech").await.unwrap(), None);
    let secret = decode_totp_secret("mzxw 6ytb oi======").expect("RFC 4648 base32");
    assert_eq!(secret, b"foobar");
    assert_eq!(decode_totp_secret("not base32!"), None);
    admin.import_totp(erin, &secret).await.unwrap();
    let viewer = Fixture::viewer(erin);
    assert!(shared.profile(&viewer).await.unwrap().totp_enabled);
}
