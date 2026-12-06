//! 列表页一次 mount 的查询次数不随行数增长，同时提交的成员改动不会让租户失去最后一个管理员，同一个人同时被加入两次只成功一次，成员页的授予上限在写入的事务里再判一次。

use super::pages::{first_page, grant_role, member_of, members_page, operator, users_page, Roles};
use super::sealer::TestSealer;
use super::{fixture, Fixture, PASSWORD, TOTP_KEY};
use crate::fly::account::{
    AccountError, FlyActor, ManagerGuard, NewAccount, SharedAccountService, TenantRoles,
};
use crate::fly::seaorm::account::{PasswordParams, SeaOrmAccountService};
use crate::fly::ResourceContract;
use sea_orm::DatabaseConnection;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// mount 先取一页，再逐行判定 `access` 与每个行内动作；调用者的角色只读一次，逐行的判定用刚列出的行。
pub(super) async fn a_page_mount_reads_the_caller_once(db: &DatabaseConnection) {
    let Fixture {
        accounts, alice, ..
    } = fixture(db).await;
    for index in 0..10 {
        let username = format!("member{index}");
        let account = NewAccount {
            username: &username,
            display_name: &username,
            password: PASSWORD,
        };
        let id = accounts.create_user(account).await.unwrap();
        accounts
            .add_member_in_tenant(id, "acme", "member")
            .await
            .unwrap();
    }
    let ops = operator(&accounts, alice).await;
    let statements = Arc::new(AtomicUsize::new(0));
    let counted = statements.clone();
    let mut measured = db.clone();
    measured.set_metric_callback(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    let key = TestSealer::from_hex(TOTP_KEY);
    let service = SeaOrmAccountService::new(measured, key, "kxed-fly-test")
        .await
        .unwrap()
        .with_password_params(PasswordParams::new(8, 1, 1, None).unwrap());
    let shared = SharedAccountService::new(Arc::new(service));
    let admin = member_of(alice, "acme");

    statements.store(0, Ordering::SeqCst);
    let members = members_page(&shared);
    let page = members.list(&admin, &first_page(25)).await.unwrap();
    assert_eq!(page.records().len(), 13);
    for row in page.records() {
        let id: i64 = row.key().to_string().parse().unwrap();
        members.access(&admin, Some(&id)).await.unwrap();
        for action in ["change_role", "remove"] {
            members
                .authorize_action(&admin, action, Some(&id))
                .await
                .unwrap();
        }
    }
    assert_eq!(
        statements.load(Ordering::SeqCst),
        2,
        "caller role and one page"
    );

    statements.store(0, Ordering::SeqCst);
    let directory = users_page(&shared);
    let page = directory.list(&ops, &first_page(25)).await.unwrap();
    for row in page.records() {
        let id: i64 = row.key().to_string().parse().unwrap();
        directory.access(&ops, Some(&id)).await.unwrap();
        for action in [
            "disable",
            "enable",
            "reset_password",
            "reset_two_factor",
            "delete",
        ] {
            directory
                .authorize_action(&ops, action, Some(&id))
                .await
                .unwrap();
        }
    }
    assert_eq!(
        statements.load(Ordering::SeqCst),
        2,
        "caller role and one page"
    );
}

/// 两个管理员同时把对方降级或移出：锁住管理员行之后只有一次生效，另一次是 `LastManager`，租户里仍有管理员。
pub(super) async fn concurrent_changes_keep_a_manager(db: &DatabaseConnection) {
    let Fixture {
        accounts,
        alice,
        bob,
        carol,
        ..
    } = fixture(db).await;
    grant_role(&accounts, bob, "acme", "admin").await;
    let managers = Roles::managers();
    let guard = ManagerGuard::keep(&managers).unwrap();
    let (demoted, removed) = tokio::join!(
        accounts.update_member_in_tenant(alice, "acme", "member", guard),
        accounts.remove_member_in_tenant(bob, "acme", guard),
    );
    let mut outcomes = [demoted, removed];
    outcomes.sort_by_key(Result::is_err);
    assert_eq!(
        outcomes,
        [Ok(()), Err(AccountError::LastManager)],
        "{outcomes:?}"
    );
    let members = accounts
        .list_members_in_tenant("acme", None, 10)
        .await
        .unwrap();
    let left = members
        .iter()
        .filter(|member| managers.iter().any(|role| *role == member.role));
    assert_eq!(left.count(), 1);

    let (first, second) = tokio::join!(
        accounts.add_member_in_tenant(carol, "acme", "member"),
        accounts.add_member_in_tenant(carol, "acme", "editor"),
    );
    let added = [first.unwrap(), second.unwrap()];
    assert_eq!(added.iter().filter(|added| **added).count(), 1, "{added:?}");
}

/// 带调用者的守卫在写入的事务里按锁住的行判定：新角色高于调用者、目标已高于调用者、调用者已被降级时都什么都不改。
pub(super) async fn the_caller_is_rechecked_inside_the_write(db: &DatabaseConnection) {
    let Fixture {
        accounts,
        alice,
        bob,
        dave,
        ..
    } = fixture(db).await;
    grant_role(&accounts, dave, "acme", "admin").await;
    let managers = Roles::managers();
    let guard = ManagerGuard::keep(&managers).unwrap();
    let guard = guard.with_actor(FlyActor::trusted_unchecked(alice), Roles::ROLES);
    let denied = Err(AccountError::Denied);
    let above = accounts
        .update_member_in_tenant(bob, "acme", "owner", guard)
        .await;
    assert_eq!(above, denied);
    grant_role(&accounts, bob, "acme", "owner").await;
    assert_eq!(
        accounts.remove_member_in_tenant(bob, "acme", guard).await,
        denied
    );
    assert_eq!(acme_role(&accounts, bob).await.as_deref(), Some("owner"));
    grant_role(&accounts, bob, "acme", "member").await;
    grant_role(&accounts, alice, "acme", "editor").await;
    let demoted = accounts
        .update_member_in_tenant(bob, "acme", "editor", guard)
        .await;
    assert_eq!(demoted, denied);
    assert_eq!(acme_role(&accounts, bob).await.as_deref(), Some("member"));
    grant_role(&accounts, alice, "acme", "admin").await;
    let allowed = accounts
        .update_member_in_tenant(bob, "acme", "editor", guard)
        .await;
    assert_eq!(allowed, Ok(()));
    assert_eq!(acme_role(&accounts, bob).await.as_deref(), Some("editor"));
}

async fn acme_role(accounts: &SeaOrmAccountService, user: i64) -> Option<String> {
    accounts.find_role_in_tenant(user, "acme").await.unwrap()
}
