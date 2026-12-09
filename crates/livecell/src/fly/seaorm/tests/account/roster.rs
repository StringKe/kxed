//! 管理面的账户查询、停用、删除与两步验证的迁入和清除。

use super::{
    challenge, current_code, drop_recovery_codes_table, find_user_row, fixture, recovery_code_rows,
    source, test_tables, Fixture, DAVE_SECRET, PASSWORD, REFERENCES_TABLE,
};
use crate::fly::account::{AccountError, AccountLogin, AccountRecord, AccountService, NewAccount};
use crate::fly::seaorm::account::tables::{RecoveryCodeCol, UserRow};
use sea_orm::sea_query::Query;
use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionTrait};

fn ids(page: &[AccountRecord]) -> Vec<i64> {
    page.iter().map(|record| record.id).collect()
}

async fn stored(db: &DatabaseConnection, id: i64) -> UserRow {
    find_user_row(db, id).await
}

async fn recovery_codes(db: &DatabaseConnection, id: i64) -> u64 {
    recovery_code_rows(db, id).await.len() as u64
}

async fn add_recovery_code(db: &DatabaseConnection, id: i64) {
    let tables = test_tables();
    let mut insert = Query::insert();
    insert
        .into_table(tables.recovery_codes_iden())
        .columns([
            RecoveryCodeCol::Id,
            RecoveryCodeCol::UserId,
            RecoveryCodeCol::Salt,
            RecoveryCodeCol::CodeHash,
            RecoveryCodeCol::Pending,
        ])
        .values_panic([
            kxed_utils::id::next_id_i64().into(),
            id.into(),
            "00".into(),
            "00".into(),
            false.into(),
        ]);
    db.execute(&insert).await.unwrap();
}

/// 按用户名查到的概况带账户 id；列表按 id 升序分页，`after` 之前的账户不出现。
pub(super) async fn accounts_are_shown_and_listed_in_pages(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    assert_eq!(
        accounts.find_by_username("dave").await.unwrap(),
        Some(AccountRecord {
            id: fixture.dave,
            identifier: "dave".to_owned(),
            identifiers: Vec::new(),
            display_name: "dave".to_owned(),
            disabled: false,
            totp_enabled: true,
        })
    );
    assert_eq!(accounts.find_by_username("nobody").await.unwrap(), None);

    let first = accounts.list_users(None, 3).await.unwrap();
    assert_eq!(ids(&first), [fixture.alice, fixture.bob, fixture.carol]);
    assert!(first.iter().all(|record| !record.totp_enabled));
    let rest = accounts.list_users(Some(fixture.carol), 3).await.unwrap();
    assert_eq!(ids(&rest), [fixture.dave]);
    assert!(accounts
        .list_users(Some(fixture.dave), 3)
        .await
        .unwrap()
        .is_empty());
}

/// 用户名前缀与存下的用户名同样规整：大小写、全角与首尾空白不影响结果，`%` 与 `_` 按字面匹配，按用户名翻页时前缀照常生效。
pub(super) async fn accounts_are_searched_by_username_prefix(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    for username in ["alfred", "al_x"] {
        let account = NewAccount {
            username,
            display_name: username,
            password: PASSWORD,
        };
        accounts.create_user(account).await.unwrap();
    }
    let names = |page: Vec<AccountRecord>| -> Vec<String> {
        page.into_iter().map(|record| record.identifier).collect()
    };
    for prefix in ["al", " ＡL", "AL"] {
        let found = accounts.list_users_by_prefix(prefix, None, 10).await;
        assert_eq!(
            names(found.unwrap()),
            ["al_x", "alfred", "alice"],
            "{prefix:?}"
        );
    }
    let found = accounts.list_users_by_prefix("al_", None, 10).await;
    assert_eq!(names(found.unwrap()), ["al_x"]);
    for literal in ["%", "a%"] {
        let found = accounts.list_users_by_prefix(literal, None, 10).await;
        assert!(found.unwrap().is_empty(), "{literal:?}");
    }
    // 区间条件的上界由末字符进位得到：`alicf` 排在 `alice` 的全部延伸之后，不在结果里。
    let account = NewAccount {
        username: "alicf",
        display_name: "alicf",
        password: PASSWORD,
    };
    accounts.create_user(account).await.unwrap();
    let found = accounts.list_users_by_prefix("alice", None, 10).await;
    assert_eq!(names(found.unwrap()), ["alice"]);
    // 按用户名的字节序翻页，下一页从上一页最后一个用户名之后开始。
    let first = accounts.list_users_by_prefix("al", None, 1).await.unwrap();
    assert_eq!(names(first), ["al_x"]);
    let next = accounts.list_users_by_prefix("al", Some("al_x"), 2);
    assert_eq!(names(next.await.unwrap()), ["alfred", "alice"]);
    let last = accounts.list_users_by_prefix("al", Some("alice"), 2);
    assert_eq!(names(last.await.unwrap()), ["alicf"]);
}

/// 停用后正确的密码也登录不了，结论与错误密码相同，不确认密码；停用前的 session 失效；启用恢复登录，停用前的 session 不恢复。
pub(super) async fn a_disabled_account_cannot_sign_in(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let viewer = Fixture::viewer(fixture.alice);
    let AccountLogin::Authenticated(before) =
        accounts.login("alice", PASSWORD, source(1)).await.unwrap()
    else {
        panic!("alice has no two-factor secret");
    };
    let pending = challenge(accounts, "dave").await;

    assert_eq!(
        accounts.set_disabled(i64::MAX, true).await,
        Err(AccountError::NotFound)
    );
    accounts.set_disabled(fixture.alice, true).await.unwrap();
    accounts.set_disabled(fixture.dave, true).await.unwrap();
    assert!(
        accounts
            .find_by_username("alice")
            .await
            .unwrap()
            .unwrap()
            .disabled
    );
    assert_eq!(
        accounts.login("alice", PASSWORD, source(1)).await,
        Err(AccountError::InvalidCredentials)
    );
    assert_eq!(
        accounts.login("alice", "a-wrong-password", source(1)).await,
        Err(AccountError::InvalidCredentials)
    );
    assert!(!accounts
        .is_session_valid(&viewer, &before.security_stamp)
        .await
        .unwrap());
    // 停用前通过密码、还没交验证码的挑战同样作废。
    assert_eq!(
        accounts
            .challenge(&pending, &current_code(DAVE_SECRET))
            .await
            .unwrap_err(),
        AccountError::Denied
    );

    accounts.set_disabled(fixture.alice, false).await.unwrap();
    accounts.set_disabled(fixture.alice, false).await.unwrap();
    assert!(matches!(
        accounts.login("alice", PASSWORD, source(1)).await,
        Ok(AccountLogin::Authenticated(_))
    ));
    assert!(!accounts
        .is_session_valid(&viewer, &before.security_stamp)
        .await
        .unwrap());
}

/// 清除两步验证后只凭密码登录，恢复码一并清掉，清除前的 session 失效。
pub(super) async fn an_administrator_clears_a_lost_two_factor_secret(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    add_recovery_code(db, fixture.dave).await;
    let before = stored(db, fixture.dave).await.stamp;

    assert_eq!(
        accounts.reset_totp(i64::MAX).await,
        Err(AccountError::NotFound)
    );
    accounts.reset_totp(fixture.dave).await.unwrap();
    let after = stored(db, fixture.dave).await;
    assert_eq!(after.totp_secret, None);
    assert_ne!(after.stamp, before);
    assert_eq!(recovery_codes(db, fixture.dave).await, 0);
    assert!(matches!(
        accounts.login("dave", PASSWORD, source(1)).await,
        Ok(AccountLogin::Authenticated(_))
    ));
    assert!(!accounts
        .is_session_valid(&Fixture::viewer(fixture.dave), &before)
        .await
        .unwrap());
}

/// 删除账户连同成员关系与恢复码，session 随之失效，用户名可以重新开户；再删同一个 id 返回 `NotFound`。
pub(super) async fn a_deleted_account_frees_its_username(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    add_recovery_code(db, fixture.dave).await;
    let stamp = stored(db, fixture.dave).await.stamp;

    accounts.delete_user(fixture.dave).await.unwrap();
    assert_eq!(accounts.find_user_id("dave").await.unwrap(), None);
    assert_eq!(
        accounts
            .find_role_in_tenant(fixture.dave, "acme")
            .await
            .unwrap(),
        None
    );
    assert_eq!(recovery_codes(db, fixture.dave).await, 0);
    assert!(!accounts
        .is_session_valid(&Fixture::viewer(fixture.dave), &stamp)
        .await
        .unwrap());
    assert_eq!(
        accounts.delete_user(fixture.dave).await,
        Err(AccountError::NotFound)
    );
    assert_eq!(
        accounts
            .find_role_in_tenant(fixture.bob, "acme")
            .await
            .unwrap()
            .as_deref(),
        Some("member")
    );

    let again = NewAccount {
        username: "dave",
        display_name: "Dave",
        password: PASSWORD,
    };
    let fresh = accounts.create_user(again).await.unwrap();
    assert_ne!(fresh, fixture.dave);
    assert_eq!(
        accounts.find_role_in_tenant(fresh, "acme").await.unwrap(),
        None
    );
}

/// 业务表经外键引用账户时 `delete_user` 返回 `Referenced`，账户与成员关系不动；`delete_user_within` 与业务行同一事务提交或回滚。
pub(super) async fn a_referenced_account_is_kept(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let table = REFERENCES_TABLE;
    let run = |sql: String| async move {
        db.execute_unprepared(&sql).await.unwrap();
    };
    let users_table = test_tables().users;
    run(format!("CREATE TABLE {table} (id BIGINT NOT NULL PRIMARY KEY, user_id BIGINT NOT NULL, FOREIGN KEY (user_id) REFERENCES {users_table} (id))")).await;
    run(format!(
        "INSERT INTO {table} (id, user_id) VALUES (1, {})",
        fixture.bob
    ))
    .await;

    assert_eq!(
        accounts.delete_user(fixture.bob).await,
        Err(AccountError::Referenced)
    );
    assert_eq!(
        accounts.find_user_id("bob").await.unwrap(),
        Some(fixture.bob)
    );
    assert_eq!(
        accounts
            .find_role_in_tenant(fixture.bob, "acme")
            .await
            .unwrap()
            .as_deref(),
        Some("member")
    );

    let txn = db.begin().await.unwrap();
    let unlink = format!("DELETE FROM {table} WHERE id = 1");
    txn.execute_unprepared(&unlink).await.unwrap();
    accounts
        .delete_user_within(&txn, fixture.bob)
        .await
        .unwrap();
    txn.commit().await.unwrap();
    assert_eq!(accounts.find_user_id("bob").await.unwrap(), None);
    assert_eq!(
        accounts
            .find_role_in_tenant(fixture.bob, "acme")
            .await
            .unwrap(),
        None
    );

    let txn = db.begin().await.unwrap();
    accounts
        .delete_user_within(&txn, fixture.carol)
        .await
        .unwrap();
    txn.rollback().await.unwrap();
    assert_eq!(
        accounts.find_user_id("carol").await.unwrap(),
        Some(fixture.carol),
        "a rolled back transaction keeps the account"
    );
    run(format!("DROP TABLE {table}")).await;
}

/// 清恢复码失败时新密钥与新安全戳一并回滚：原密钥、原 session 与原恢复码保持不变，重跑命令才整体生效。
pub(super) async fn a_failed_import_keeps_the_previous_two_factor_secret(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let before = stored(db, fixture.dave).await;
    drop_recovery_codes_table(db).await;

    assert_eq!(
        accounts
            .import_totp(fixture.dave, b"another-totp-secret!")
            .await,
        Err(AccountError::Unavailable)
    );
    assert_eq!(
        accounts.reset_totp(fixture.dave).await,
        Err(AccountError::Unavailable)
    );
    assert_eq!(stored(db, fixture.dave).await, before);
}
