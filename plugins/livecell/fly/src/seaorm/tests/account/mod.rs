//! 参考账户 service 在真实库上的合同：一次性码、恢复码、安全戳轮换、成员资格与三维限流。
//! 每个用例从空表开始，SQLite 用例与共享库用例跑同一组断言。

mod admin;
mod administration;
#[cfg(feature = "storage-sqlite")]
mod impersonated_log;
mod indexes;
mod limits;
mod members;
mod page_load;
mod page_rules;
mod pages;
mod register;
mod rehash;
mod rekey;
mod roster;
mod sealer;
mod totp;
mod upgrade;
mod users_page;
pub(super) mod within;

use crate::account::{AccountLogin, AccountPrincipal, AccountService, NewAccount};
use crate::seaorm::account::tables::{login_limit, membership, recovery_code, tenant, user};
use crate::seaorm::account::{totp_code, PasswordParams, SeaOrmAccountService, STEP_SECONDS};
use kxed_livecell_sdui::Viewer;
use sea_orm::sea_query::Table;
use sea_orm::{ConnectionTrait, DatabaseConnection, EntityTrait};
use sealer::TestSealer;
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
    totp::disabled_accounts_are_blocked_even_with_unchanged_stamps(db).await;
    limits::pair(db).await;
    limits::source_spray(db).await;
    limits::many_sources(db).await;
    limits::success_keeps_source_count(db).await;
    limits::ipv6_prefix(db).await;
    limits::unknown_source(db).await;
    limits::concurrent_guesses(db).await;
    limits::unknown_username_is_indistinguishable(db).await;
    limits::username_variants_share_one_quota(db).await;
    register::register_prunes_expired_rows_and_shares_the_login_source_quota(db).await;
    members::memberships(db).await;
    members::capped_memberships(db).await;
    members::members_are_listed_per_tenant(db).await;
    pages::members_page_is_scoped_to_the_viewer_tenant(db).await;
    pages::operators_are_not_managed_from_the_members_page(db).await;
    users_page::users_page_is_for_operators_only(db).await;
    indexes::the_prefix_search_reads_the_username_index(db).await;
    page_rules::roles_come_from_the_declared_list_and_stop_at_the_callers_own(db).await;
    page_rules::a_demoted_or_foreign_caller_is_refused(db).await;
    page_rules::sensitive_actions_confirm_the_callers_password(db).await;
    page_rules::wrong_confirmations_share_the_password_quota(db).await;
    page_rules::operators_provision_a_tenant_with_its_first_manager(db).await;
    page_rules::members_without_an_account_row_do_not_hide_later_pages(db).await;
    page_load::a_page_mount_reads_the_caller_once(db).await;
    page_load::concurrent_changes_keep_a_manager(db).await;
    page_load::the_caller_is_rechecked_inside_the_write(db).await;
    administration::administration(db).await;
    admin::through_the_shared_service(db).await;
    roster::accounts_are_shown_and_listed_in_pages(db).await;
    roster::accounts_are_searched_by_username_prefix(db).await;
    roster::a_disabled_account_cannot_sign_in(db).await;
    roster::a_deleted_account_frees_its_username(db).await;
    roster::a_referenced_account_is_kept(db).await;
    roster::an_administrator_clears_a_lost_two_factor_secret(db).await;
    roster::a_failed_import_keeps_the_previous_two_factor_secret(db).await;
    rekey::rekey_moves_old_secrets_to_the_new_key(db).await;
    rehash::a_login_upgrades_a_hash_with_old_parameters(db).await;
    upgrade::an_older_users_table_gains_the_disabled_column(db).await;
    upgrade::migrations_roll_back_in_reverse_and_apply_again(db).await;
    upgrade::older_usernames_are_normalized(db).await;
    drop_tables(db).await;
}

/// 与 `run` 里同一条注册用例，单独成名让 `test(/register/)` 选得到。
#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn sqlite_register_prunes_and_shares_the_login_source_quota() {
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    register::register_prunes_expired_rows_and_shares_the_login_source_quota(&db).await;
    drop_tables(&db).await;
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
    let key = TestSealer::from_hex(TOTP_KEY);
    let params = PasswordParams::new(8, 1, 1, None).unwrap();
    let accounts = SeaOrmAccountService::new(db.clone(), key, "kxed-fly-test")
        .await
        .unwrap()
        .with_password_params(params);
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

async fn challenge(accounts: &SeaOrmAccountService, username: &str) -> AccountPrincipal {
    match accounts
        .login(username, PASSWORD, source(1))
        .await
        .expect("password accepted")
    {
        AccountLogin::Challenge(principal) => principal,
        AccountLogin::Authenticated(_) => {
            panic!("{username} must be challenged for two-factor")
        }
    }
}
