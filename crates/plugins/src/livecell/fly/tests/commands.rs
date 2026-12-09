//! `fly user` 命令经分发器的同一次序（先 `check` 再命令体）作用于 SeaORM 账户表：`--id` 与用户名选中同一个账户，确认提示写出它的 id 与存下的用户名，删除提交后立即撤销这个 subject 的认证记录；业务表经外键引用账户时 409 `account_referenced`，账户与认证记录都不动。
//! handler 经 `FlyAdmin::delete_user_within` 在自己的事务里删账户，错误与命令同一组状态码与 code。

use crate::auth::{AppCtxAuth, LoginOptions, LoginStep};
use crate::livecell::{AppCtxLivecell, FlyAccountPlugin, FlyAccounts, FlyDatabaseAccountPlugin};
use crate::seaorm::sea_orm::{ConnectionTrait, TransactionTrait};
use crate::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use crate::seaorm::{AppCtxDatabase, MigrationLock, SeaOrmPlugin};
use kxed_core::command::{command_registrations, CommandRegistration, Output, ParsedArgs};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppCtx, AppErr, SecretString, StatusCode};
use kxed_livecell::fly::account::NewAccount;
use kxed_livecell::fly::seaorm::SeaOrmAccountService;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
pub(super) const PASSWORD: &str = "fly-command-password";

struct Migrator;

impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        SeaOrmAccountService::migrations(super::seaorm::tables())
    }
}

pub(super) fn registration(path: &[&str]) -> &'static CommandRegistration {
    command_registrations()
        .into_iter()
        .find(|registration| registration.path == path)
        .unwrap_or_else(|| panic!("{path:?} is declared"))
}

pub(super) async fn run(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Result<Output, AppErr> {
    let registration = registration(path);
    let parsed = (registration.parse)(args).unwrap();
    (registration.check)(&*parsed, ctx).await?;
    (registration.run)(parsed, ctx.clone()).await
}

/// 确认提示里写出的目标，分发器在 `check` 之后、提示之前求值。
async fn target(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Option<String> {
    let registration = registration(path);
    let mut parsed = (registration.parse)(args).unwrap();
    (registration.target)(&mut *parsed, ctx).await.unwrap()
}

/// 命令拒绝进程内的内存库，用例在一个新建的临时目录里用 SQLite 文件，结束时整个目录删掉。
pub(super) fn scratch() -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let nanos = UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let name = format!(
        "kxed-fly-commands-{}-{nanos}-{sequence}",
        std::process::id()
    );
    let directory = std::env::temp_dir().join(name);
    std::fs::create_dir(&directory).unwrap();
    directory
}

/// 账户表在 `directory` 下的 SQLite 文件里，经 `FlyAccountPlugin::seaorm` 启动，已建好租户 `acme`。
pub(super) async fn booted(directory: &Path) -> RunningPluginHarness {
    booted_with(directory, |plugin| plugin).await
}

/// 同 [`booted`]，`configure` 在注册前改动账户 plugin，例如登记租户角色与运维范围。
pub(super) async fn booted_with(
    directory: &Path,
    configure: impl FnOnce(FlyDatabaseAccountPlugin) -> FlyDatabaseAccountPlugin,
) -> RunningPluginHarness {
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.join("fly.sqlite").display()
    );
    let plugin =
        FlyAccountPlugin::seaorm("/account", "/t/{tenant}/admin", super::seaorm::tables()).unwrap();
    let running = PluginHarness::new()
        .config_override("database.url", url.as_str())
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("fly.tests")))
        .plugin(configure(plugin))
        .boot()
        .await
        .unwrap();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    admin.create_tenant("acme", "Acme").await.unwrap();
    running
}

/// 开户、加入租户并签出一个 token，返回账户 id（也是 token 的 subject）。
pub(super) async fn signed_in(ctx: &AppCtx, accounts: &FlyAccounts, username: &str) -> String {
    let admin = accounts.admin().unwrap();
    let account = NewAccount {
        username,
        display_name: username,
        password: PASSWORD,
    };
    let id = admin.create_user(account).await.unwrap();
    admin
        .add_member_in_tenant(id, "acme", "member")
        .await
        .unwrap();
    let two_factor = ctx.fly_two_factor().unwrap();
    let password = SecretString::from(PASSWORD);
    let login = two_factor.login(username, password, Some("acme")).await;
    let Ok(LoginStep::Authenticated(principal)) = login else {
        panic!("{username} signs in with the password alone");
    };
    let sessions = ctx.auth_sessions().unwrap();
    sessions
        .issue_token(principal.clone(), LoginOptions::default())
        .await
        .unwrap();
    assert_eq!(
        sessions.sessions(&principal.subject).await.unwrap().len(),
        1
    );
    principal.subject
}

#[tokio::test]
async fn deleting_an_account_revokes_its_sessions_and_a_reference_keeps_it() {
    let directory = scratch();
    let mut running = booted(&directory).await;
    let ctx = running.app().clone();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let sessions = ctx.auth_sessions().unwrap();

    let erin = signed_in(&ctx, &accounts, "erin").await;
    let mut by_id = ParsedArgs::new();
    by_id.push("id", erin.as_str());
    let shown = run(&ctx, &["fly", "user", "show"], &by_id).await.unwrap();
    assert_eq!(shown.to_json()["username"], "erin");
    let mut by_name = ParsedArgs::new();
    by_name.push("username", "\u{ff25}RIN");
    let resolved = Some(format!("user {erin} \"erin\""));
    for args in [&by_id, &by_name] {
        assert_eq!(
            target(&ctx, &["fly", "user", "delete"], args).await,
            resolved
        );
    }
    let deleted = run(&ctx, &["fly", "user", "delete"], &by_id).await.unwrap();
    assert_eq!(deleted.to_json()["deleted"], true);
    assert!(sessions.sessions(&erin).await.unwrap().is_empty());
    let gone = run(&ctx, &["fly", "user", "delete"], &by_id)
        .await
        .unwrap_err();
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    assert!(gone.to_string().contains(&format!("id {erin}")), "{gone}");

    let frank = signed_in(&ctx, &accounts, "frank").await;
    let db = ctx.db().unwrap();
    let table = "fly_command_account_refs";
    for sql in [
        format!("CREATE TABLE {table} (id BIGINT NOT NULL PRIMARY KEY, user_id BIGINT NOT NULL, FOREIGN KEY (user_id) REFERENCES {} (id))", super::seaorm::tables().users),
        format!("INSERT INTO {table} (id, user_id) VALUES (1, {frank})"),
    ] {
        db.execute_unprepared(&sql).await.unwrap();
    }
    let mut by_name = ParsedArgs::new();
    by_name.push("username", "frank");
    let path = ["fly", "user", "delete"];
    let referenced = run(&ctx, &path, &by_name).await.unwrap_err();
    assert_eq!(referenced.status(), StatusCode::CONFLICT);
    assert_eq!(referenced.code(), Some("account_referenced"));
    assert_eq!(sessions.sessions(&frank).await.unwrap().len(), 1);
    assert!(admin.find_user_id("frank").await.unwrap().is_some());

    // handler 的写法：账户与引用它的业务行在同一个事务里删，提交后一起消失。
    let frank: i64 = frank.parse().unwrap();
    let published = ctx.fly_accounts().unwrap();
    let within = published.admin().unwrap();
    let txn = db.begin().await.unwrap();
    let missing = within.delete_user_within(&txn, frank + 1000).await;
    assert_eq!(missing.unwrap_err().status(), StatusCode::NOT_FOUND);
    let still_referenced = within.delete_user_within(&txn, frank).await.unwrap_err();
    assert_eq!(still_referenced.code(), Some("account_referenced"));
    let unlink = format!("DELETE FROM {table} WHERE user_id = {frank}");
    txn.execute_unprepared(&unlink).await.unwrap();
    within.delete_user_within(&txn, frank).await.unwrap();
    txn.commit().await.unwrap();
    assert_eq!(admin.find_user_id("frank").await.unwrap(), None);

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}
