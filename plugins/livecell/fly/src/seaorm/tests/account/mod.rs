//! 参考账户 service 在真实库上的合同：一次性码、恢复码、安全戳轮换、成员资格与三维限流。
//! 每个用例从空表开始，SQLite 用例与共享库用例跑同一组断言。

mod admin;
mod limits;
mod rehash;
mod rekey;
mod roster;
mod second_factor;
mod totp;
mod upgrade;

use crate::account::{AccountChallenge, AccountError, AccountLogin, AccountService, NewAccount};
use crate::seaorm::account::tables::{login_limit, membership, recovery_code, tenant, user};
use crate::seaorm::account::{
    totp_code, PasswordParams, SeaOrmAccountService, TotpKey, STEP_SECONDS,
};
use kxed_livecell_sdui::Viewer;
use sea_orm::sea_query::Table;
use sea_orm::{ConnectionTrait, DatabaseConnection, EntityTrait};
use std::net::IpAddr;
use std::time::{SystemTime, UNIX_EPOCH};

const PASSWORD: &str = "seed-password-for-unit-tests";
const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const DAVE_SECRET: &[u8; 20] = b"kxed-fly-tenant-dave";

pub(super) async fn run(db: &DatabaseConnection) {
    totp::codes_are_single_use(db).await;
    totp::recovery_codes_and_stamp_rotation(db).await;
    totp::expired_enrollment(db).await;
    totp::confirmation_rate_limit(db).await;
    totp::disable_requires_a_code(db).await;
    totp::disable_rate_limit(db).await;
    second_factor::storage_for_json_login(db).await;
    limits::pair(db).await;
    limits::source_spray(db).await;
    limits::many_sources(db).await;
    limits::success_keeps_source_count(db).await;
    limits::ipv6_prefix(db).await;
    limits::unknown_source(db).await;
    limits::concurrent_guesses(db).await;
    limits::unknown_username_is_indistinguishable(db).await;
    limits::username_variants_share_one_quota(db).await;
    memberships(db).await;
    administration(db).await;
    admin::through_the_shared_service(db).await;
    roster::accounts_are_shown_and_listed_in_pages(db).await;
    roster::a_disabled_account_cannot_sign_in(db).await;
    roster::a_deleted_account_frees_its_username(db).await;
    roster::a_referenced_account_is_kept(db).await;
    roster::an_administrator_clears_a_lost_second_factor(db).await;
    roster::a_failed_import_keeps_the_previous_second_factor(db).await;
    rekey::rekey_moves_old_secrets_to_the_new_key(db).await;
    rehash::a_login_upgrades_a_hash_with_old_parameters(db).await;
    upgrade::an_older_users_table_gains_the_disabled_column(db).await;
    upgrade::migrations_roll_back_in_reverse_and_apply_again(db).await;
    upgrade::older_usernames_are_normalized(db).await;
    drop_tables(db).await;
}

pub(super) struct Fixture {
    accounts: SeaOrmAccountService,
    db: DatabaseConnection,
    alice: i64,
    bob: i64,
    carol: i64,
    dave: i64,
}

impl Fixture {
    fn viewer(id: i64) -> Viewer {
        Viewer::authenticated(id.to_string())
    }
}

async fn drop_table<E: EntityTrait>(db: &DatabaseConnection, entity: E) {
    db.execute(&Table::drop().table(entity).if_exists().to_owned())
        .await
        .unwrap();
}

/// 外键用例建的业务表引用 `fly_users`；它中途失败留下这张表时，先删掉才删得动账户表。
const REFERENCES_TABLE: &str = "fly_test_account_refs";

async fn drop_tables(db: &DatabaseConnection) {
    let references = format!("DROP TABLE IF EXISTS {REFERENCES_TABLE}");
    db.execute_unprepared(&references).await.unwrap();
    drop_table(db, recovery_code::Entity).await;
    drop_table(db, login_limit::Entity).await;
    drop_table(db, membership::Entity).await;
    drop_table(db, user::Entity).await;
    drop_table(db, tenant::Entity).await;
}

/// 测试用最小 argon2 参数：限流用例要连续失败几十次，默认参数在 debug 构建下每次要一秒以上。
async fn fixture(db: &DatabaseConnection) -> Fixture {
    drop_tables(db).await;
    SeaOrmAccountService::create_tables(db).await.unwrap();
    SeaOrmAccountService::create_tables(db).await.unwrap();
    let key = TotpKey::from_hex(TOTP_KEY).unwrap();
    let params = PasswordParams::new(8, 1, 1, None).unwrap();
    let accounts = SeaOrmAccountService::new(db.clone(), key, "kxed-fly-test")
        .unwrap()
        .password_params(params)
        .unwrap();
    for (id, name) in [("acme", "Acme Corp"), ("globex", "Globex Inc")] {
        accounts.create_tenant(id, name).await.unwrap();
    }
    let mut ids = Vec::new();
    for (username, tenant, role) in [
        ("alice", "acme", "admin"),
        ("bob", "acme", "member"),
        ("carol", "globex", "admin"),
        ("dave", "acme", "member"),
    ] {
        let account = NewAccount {
            username,
            display_name: username,
            password: PASSWORD,
        };
        let id = accounts.create_user(account).await.unwrap();
        accounts.add_member(id, tenant, role).await.unwrap();
        ids.push(id);
    }
    accounts.import_totp(ids[3], DAVE_SECRET).await.unwrap();
    Fixture {
        accounts,
        db: db.clone(),
        alice: ids[0],
        bob: ids[1],
        carol: ids[2],
        dave: ids[3],
    }
}

fn source(last: u8) -> Option<IpAddr> {
    Some(IpAddr::from([192, 0, 2, last]))
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn current_code(secret: &[u8]) -> String {
    totp_code(secret, now().div_euclid(STEP_SECONDS))
}

async fn challenge(accounts: &SeaOrmAccountService, username: &str) -> AccountChallenge {
    match accounts
        .login(username, PASSWORD, source(1))
        .await
        .expect("password accepted")
    {
        AccountLogin::Challenge(challenge) => challenge,
        AccountLogin::Authenticated(_) => {
            panic!("{username} must be challenged for a second factor")
        }
    }
}

async fn memberships(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let carol = Fixture::viewer(fixture.carol);
    assert_eq!(
        accounts.select_tenant(&carol, "acme").await.unwrap_err(),
        AccountError::Denied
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
        panic!("carol has no second factor");
    };
    let session = carol.with_tenant("globex");
    assert!(accounts
        .session_valid(&session, &principal.security_stamp)
        .await
        .unwrap());
    accounts
        .remove_member(fixture.carol, "globex")
        .await
        .unwrap();
    assert!(!accounts
        .session_valid(&session, &principal.security_stamp)
        .await
        .unwrap());
    assert!(accounts
        .tenants(&Fixture::viewer(fixture.carol))
        .await
        .unwrap()
        .is_empty());
}

async fn administration(db: &DatabaseConnection) {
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
        accounts.find_user("alice").await.unwrap(),
        Some(fixture.alice)
    );
    assert_eq!(accounts.find_user("erin").await.unwrap(), None);
    accounts
        .add_member(fixture.alice, "acme", "member")
        .await
        .unwrap();
    assert_eq!(
        accounts
            .role(fixture.alice, "acme")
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
        panic!("alice has no second factor");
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
        .session_valid(&alice, &before.security_stamp)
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
