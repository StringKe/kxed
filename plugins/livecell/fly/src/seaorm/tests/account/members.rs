//! 租户切换、成员资格判定与移出成员后的会话失效。

use super::{fixture, source, Fixture, PASSWORD};
use crate::account::{AccountError, AccountLogin, AccountService};
use sea_orm::DatabaseConnection;

pub(super) async fn memberships(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let carol = Fixture::viewer(fixture.carol);
    assert_eq!(
        accounts.select_tenant(&carol, "acme").await.unwrap_err(),
        AccountError::NotMember
    );
    accounts.select_tenant(&carol, "globex").await.unwrap();
    let tenants = accounts.tenants(&carol).await.unwrap();
    assert_eq!(
        tenants
            .iter()
            .map(|tenant| (tenant.id.as_str(), tenant.name.as_str()))
            .collect::<Vec<_>>(),
        [("globex", "Globex Inc")]
    );
    assert!(!accounts
        .allows("admin", &carol.clone().with_tenant("acme"), "/t/acme")
        .await
        .unwrap());
    assert!(accounts
        .allows("admin", &carol.clone().with_tenant("globex"), "/t/globex")
        .await
        .unwrap());
    assert!(!accounts
        .allows("admin", &Fixture::viewer(fixture.bob), "/t/acme")
        .await
        .unwrap());
    assert_eq!(
        accounts
            .role(fixture.alice, "acme")
            .await
            .unwrap()
            .as_deref(),
        Some("admin")
    );

    let AccountLogin::Authenticated(principal) =
        accounts.login("carol", PASSWORD, source(1)).await.unwrap()
    else {
        panic!("carol has no two-factor secret");
    };
    let session = carol.with_tenant("globex");
    assert!(accounts
        .is_session_valid(&session, &principal.security_stamp)
        .await
        .unwrap());
    accounts
        .remove_member(fixture.carol, "globex")
        .await
        .unwrap();
    assert!(!accounts
        .is_session_valid(&session, &principal.security_stamp)
        .await
        .unwrap());
    assert!(accounts
        .tenants(&Fixture::viewer(fixture.carol))
        .await
        .unwrap()
        .is_empty());
}
