//! 列表页一次 mount 的查询次数不随行数增长，同时提交的成员改动不会让租户失去最后一个管理者，同一个人同时被加入两次只成功一次。

use super::pages::{first_page, member_of, members_page, operator, set_role, users_page};
use super::{fixture, Fixture, PASSWORD, TOTP_KEY};
use crate::account::{MemberChange, NewAccount, SharedAccountService};
use crate::seaorm::account::{PasswordParams, SeaOrmAccountService, TotpKey};
use crate::ResourceContract;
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
        accounts.add_member(id, "acme", "member").await.unwrap();
    }
    let ops = operator(&accounts, alice).await;
    let statements = Arc::new(AtomicUsize::new(0));
    let counted = statements.clone();
    let mut measured = db.clone();
    measured.set_metric_callback(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    let key = TotpKey::from_hex(TOTP_KEY).unwrap();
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

/// 两个管理者同时把对方降级或移出：锁住管理者行之后只有一次生效，租户里仍有管理者。
pub(super) async fn concurrent_changes_keep_a_manager(db: &DatabaseConnection) {
    let Fixture {
        accounts,
        alice,
        bob,
        carol,
        ..
    } = fixture(db).await;
    set_role(&accounts, bob, "acme", "admin").await;
    let managers = ["owner", "admin"];
    let (demoted, removed) = tokio::join!(
        accounts.change_member(alice, "acme", MemberChange::Role("member"), &managers),
        accounts.change_member(bob, "acme", MemberChange::Remove, &managers),
    );
    let applied = [demoted.unwrap(), removed.unwrap()];
    assert_eq!(
        applied.iter().filter(|applied| **applied).count(),
        1,
        "{applied:?}"
    );
    let members = accounts.list_members("acme", None, 10).await.unwrap();
    let left = members
        .iter()
        .filter(|member| managers.contains(&member.role.as_str()));
    assert_eq!(left.count(), 1);

    let (first, second) = tokio::join!(
        accounts.add_member(carol, "acme", "member"),
        accounts.add_member(carol, "acme", "editor"),
    );
    let added = [first.unwrap(), second.unwrap()];
    assert_eq!(added.iter().filter(|added| **added).count(), 1, "{added:?}");
}
