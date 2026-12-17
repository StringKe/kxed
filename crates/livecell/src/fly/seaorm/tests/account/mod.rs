//! 参考账户 service 在真实库上的合同：一次性码、恢复码、安全戳轮换、成员资格与三维限流。
//! 每个用例从空表开始，SQLite 用例与共享库用例跑同一组断言。

mod admin;
mod administration;
#[cfg(feature = "fly-sqlite")]
mod impersonated_log;
mod indexes;
mod limits;
mod members;
mod page_load;
mod page_rules;
mod pages;
mod recovery_regen;
mod register;
mod rehash;
mod rekey;
mod resource_sorting;
mod roster;
mod sealer;
mod sorting;
mod totp;
mod upgrade;
mod users_page;
pub(super) mod within;

use crate::fly::account::{AccountLogin, AccountPrincipal, AccountService, NewAccount};
use crate::fly::seaorm::account::tables::{
    decode_row, AccountTables, RecoveryCodeCol, RecoveryCodeRow, UserCol, UserRow,
};
use crate::fly::seaorm::account::{totp_code, PasswordParams, SeaOrmAccountService, STEP_SECONDS};
use crate::sdui::Viewer;
use sea_orm::sea_query::{Expr, ExprTrait, Query, Table};
use sea_orm::{ConnectionTrait, DatabaseConnection};
use sea_orm_migration::SchemaManager;
use sealer::TestSealer;
use std::net::IpAddr;
use std::time::{SystemTime, UNIX_EPOCH};

const PASSWORD: &str = "seed-password-for-unit-tests";
const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const DAVE_SECRET: &[u8; 20] = b"kxed-fly-tenant-dave";

pub(super) fn test_tables() -> AccountTables {
    AccountTables::with_prefix("test_acc").unwrap()
}

pub(super) async fn find_user_row(db: &DatabaseConnection, id: i64) -> UserRow {
    let tables = test_tables();
    let query = Query::select()
        .columns(UserCol::ALL)
        .from(tables.users_iden())
        .and_where(Expr::col(UserCol::Id).eq(id))
        .to_owned();
    decode_row(db.query_one(&query).await.unwrap().unwrap()).unwrap()
}

pub(super) async fn all_user_rows(db: &DatabaseConnection) -> Vec<UserRow> {
    let tables = test_tables();
    let query = Query::select()
        .columns(UserCol::ALL)
        .from(tables.users_iden())
        .to_owned();
    db.query_all(&query)
        .await
        .unwrap()
        .into_iter()
        .map(|row| decode_row(row).unwrap())
        .collect()
}

pub(super) async fn recovery_code_rows(
    db: &DatabaseConnection,
    user_id: i64,
) -> Vec<RecoveryCodeRow> {
    let tables = test_tables();
    let query = Query::select()
        .columns([
            RecoveryCodeCol::Id,
            RecoveryCodeCol::UserId,
            RecoveryCodeCol::Salt,
            RecoveryCodeCol::CodeHash,
            RecoveryCodeCol::Pending,
        ])
        .from(tables.recovery_codes_iden())
        .and_where(Expr::col(RecoveryCodeCol::UserId).eq(user_id))
        .to_owned();
    db.query_all(&query)
        .await
        .unwrap()
        .into_iter()
        .map(|row| decode_row(row).unwrap())
        .collect()
}

pub(super) async fn run(db: &DatabaseConnection) {
    totp::codes_are_single_use(db).await;
    totp::recovery_codes_and_stamp_rotation(db).await;
    recovery_regen::regenerate_recovery_codes_contract(db).await;
    totp::expired_enrollment(db).await;
    totp::confirmation_rate_limit(db).await;
    totp::disable_requires_a_code(db).await;
    totp::disable_rate_limit(db).await;
    totp::disabled_accounts_are_blocked_even_with_unchanged_stamps(db).await;
    totp::forced_password_change_and_forced_totp_enforce_preconditions(db).await;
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
    users_page::users_page_is_for_operators_only(db).await;
    sorting::seaorm_sorted_queries_and_cursors(db).await;
    resource_sorting::account_resources_sort_and_paginate(db).await;
    indexes::the_prefix_search_reads_the_username_index(db).await;
    page_rules::a_demoted_or_foreign_caller_is_refused(db).await;
    page_rules::sensitive_actions_confirm_the_callers_password(db).await;
    page_rules::wrong_confirmations_share_the_password_quota(db).await;
    page_rules::operators_provision_a_tenant_with_its_first_manager(db).await;
    page_rules::members_without_an_account_row_do_not_hide_later_pages(db).await;
    page_load::concurrent_member_add_is_idempotent(db).await;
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
    upgrade::migrations_roll_back_in_reverse_and_apply_again(db).await;
    drop_tables(db).await;
}

/// 与 `run` 里同一条注册用例，单独成名让 `test(/register/)` 选得到。
#[cfg(feature = "fly-sqlite")]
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

/// 外键用例建的业务表引用账户用户表；它中途失败留下这张表时，先删掉才删得动账户表。
const REFERENCES_TABLE: &str = "fly_test_account_refs";

async fn drop_tables(db: &DatabaseConnection) {
    let references = format!("DROP TABLE IF EXISTS {REFERENCES_TABLE}");
    db.execute_unprepared(&references).await.unwrap();
    let manager = SchemaManager::new(db);
    for migration in SeaOrmAccountService::migrations(test_tables())
        .into_iter()
        .rev()
    {
        migration.down(&manager).await.unwrap();
    }
}

pub(super) async fn drop_recovery_codes_table(db: &DatabaseConnection) {
    let tables = test_tables();
    db.execute(
        &Table::drop()
            .table(tables.recovery_codes_iden())
            .if_exists()
            .to_owned(),
    )
    .await
    .unwrap();
}

/// 测试用最小 argon2 参数：限流用例要连续失败几十次，默认参数在 debug 构建下每次要一秒以上。
async fn fixture(db: &DatabaseConnection) -> Fixture {
    drop_tables(db).await;
    let tables = test_tables();
    let manager = SchemaManager::new(db);
    for _ in 0..2 {
        for migration in SeaOrmAccountService::migrations(tables.clone()) {
            migration.up(&manager).await.unwrap();
        }
    }
    let key = TestSealer::from_hex(TOTP_KEY);
    let params = PasswordParams::new(8, 1, 1, None).unwrap();
    let accounts = SeaOrmAccountService::new(db.clone(), key, "kxed-fly-test", tables)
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
        assert!(id > 0, "SnowflakeId must be positive: {id}");
        accounts
            .add_member_in_tenant(id, tenant, role)
            .await
            .unwrap();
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
