//! `auth user` 与 `auth totp` 命令经分发器的同一次序（先 `check` 再命令体）作用于账户表；
//! `auth user password` 与 `auth user create` 在子进程里读 stdin 的第一行，与运维在脚本里的用法相同。

use super::{accounts, password, unique};
use crate::{
    hash_recovery_code, recovery_codes, AuthSessions, LoginOptions, LoginStep, TotpAccounts,
    TotpSecret, TwoFactorAccounts,
};
use kxed_core::command::{command_registrations, CommandRegistration, Output, ParsedArgs};
use kxed_core::testing::{RunningPluginHarness, EVENT_LIMIT};
use kxed_core::{AppCtx, AppErr, ExposeSecret, SecretString};
use serde_json::json;
use std::process::Stdio;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

/// 设了它们的 `shared_database_accounts_contract` 是 `auth user password` 与 `auth user create` 的子进程入口，值是用户名。
pub(super) const PASSWORD_CHILD: &str = "KXED_TEST_AUTH_CHILD_PASSWORD_USER";
pub(super) const CREATE_CHILD: &str = "KXED_TEST_AUTH_CHILD_CREATE_USER";
const RENEWED: &str = "staple battery horse correct";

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

pub(super) fn username(name: &str) -> ParsedArgs {
    let mut args = ParsedArgs::new();
    args.push("username", name);
    args
}

/// 子进程入口：`command` 是 `password` 或 `create`，新密码来自 stdin。
pub(super) async fn run_child(url: &str, command: &str, user: &str) {
    let mut running = super::harness(url).boot().await.unwrap();
    let path = ["auth", "user", command];
    let output = run(running.app(), &path, &username(user)).await.unwrap();
    assert!(output.to_json()["user"].is_i64(), "{}", output.to_json());
    running.shutdown().await.unwrap();
}

/// 子进程连同一个库并可能等 DDL 锁，挂住时在 [`EVENT_LIMIT`] 后杀掉，失败信息带上它的 stderr。
async fn spawn_with_stdin(url: &str, child: &str, user: &str, line: &str) {
    let mut process = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::accounts::shared_database_accounts_contract",
            "--ignored",
        ])
        .env("KXED_TEST_AUTH_DATABASE_URL", url)
        .env(child, user)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = process.stdin.take().unwrap();
    stdin
        .write_all(format!("{line}\n").as_bytes())
        .await
        .unwrap();
    drop(stdin);
    let mut stderr = process.stderr.take().unwrap();
    let errors = tokio::spawn(async move {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text).await;
        text
    });
    let status = match tokio::time::timeout(EVENT_LIMIT, process.wait()).await {
        Ok(status) => Some(status.unwrap()),
        Err(_) => {
            process.kill().await.unwrap();
            None
        }
    };
    let errors = errors.await.unwrap();
    assert!(
        status.is_some_and(|status| status.success()),
        "{child} for {user} ended with {status:?}:\n{errors}"
    );
}

/// 运维在脚本里建账户：密码来自 stdin，新账户随即能用它登录。
/// 命令体读回 id 不是整数、刚建的账户读不到时返回 `AppErr::invariant`，这两支没有分类用例：命令直接构造
/// `with_accounts()` 的 `SeaOrmAccounts`，`register` 只发整数 subject 且同一连接上读得回，没有可注入的替身。
async fn create_from_stdin(running: &RunningPluginHarness, url: &str) {
    let ivan = unique("ivan");
    spawn_with_stdin(url, CREATE_CHILD, &ivan, RENEWED).await;
    let created = accounts(running)
        .login(&ivan, SecretString::from(RENEWED))
        .await;
    assert!(matches!(created, Ok(LoginStep::Authenticated(_))));
}

/// 子进程重置密码后，本进程签出的 token 失效，旧密码 401，新密码可以登录。
async fn password_from_stdin(running: &RunningPluginHarness, url: &str, user: &str) {
    let accounts = accounts(running);
    let auth = running.require_state::<AuthSessions>().unwrap();
    let LoginStep::Authenticated(principal) = accounts.login(user, password()).await.unwrap()
    else {
        panic!("an account without TOTP signs in with the password alone");
    };
    let issued = auth
        .issue_token(principal, LoginOptions::default())
        .await
        .unwrap();
    let token = issued.token.expose_secret().to_owned();
    spawn_with_stdin(url, PASSWORD_CHILD, user, RENEWED).await;
    assert!(auth.authenticate_token(&token).await.is_err());
    let old = accounts.login(user, password()).await;
    assert_eq!(old.err().map(|error| error.status().as_u16()), Some(401));
    let renewed = accounts.login(user, SecretString::from(RENEWED)).await;
    assert!(matches!(renewed, Ok(LoginStep::Authenticated(_))));
}

pub(super) async fn contract(running: &RunningPluginHarness, url: &str) {
    let ctx = running.app().clone();
    let accounts = accounts(running);
    let auth = running.require_state::<AuthSessions>().unwrap();
    let frank = unique("frank");
    let principal = accounts.register(&frank, password()).await.unwrap();
    let id: i64 = principal.subject.parse().unwrap();
    let token = auth
        .issue_token(principal.clone(), LoginOptions::default())
        .await
        .unwrap();
    let token = token.token.expose_secret().to_owned();

    let shown = run(
        &ctx,
        &["auth", "user", "show"],
        &username(&frank.to_uppercase()),
    )
    .await
    .unwrap();
    assert_eq!(
        shown.to_json(),
        json!({ "user": id, "username": frank, "disabled": false, "totp": false })
    );
    let mut page = ParsedArgs::new();
    page.push("after", (id - 1).to_string()).push("limit", "1");
    let listed = run(&ctx, &["auth", "user", "list"], &page)
        .await
        .unwrap()
        .to_json();
    assert_eq!(listed["items"][0]["user"], json!(id), "{listed}");

    let missing = run(&ctx, &["auth", "user", "disable"], &username("nobody-here"))
        .await
        .unwrap_err();
    assert_eq!(missing.status().as_u16(), 404);
    let disabled = run(&ctx, &["auth", "user", "disable"], &username(&frank))
        .await
        .unwrap();
    assert_eq!(disabled.to_json(), json!({ "user": id, "disabled": true }));
    assert!(auth.authenticate_token(&token).await.is_err());
    assert!(accounts.login(&frank, password()).await.is_err());
    run(&ctx, &["auth", "user", "enable"], &username(&frank))
        .await
        .unwrap();
    assert!(
        auth.authenticate_token(&token).await.is_err(),
        "tokens from before the disable stay ended"
    );

    let codes = recovery_codes(1).unwrap();
    let hashes = vec![hash_recovery_code(&codes[0]).unwrap().unwrap()];
    let secret = TotpSecret::generate().unwrap();
    assert!(accounts
        .enable_totp(&principal.subject, &secret, 1, hashes)
        .await
        .unwrap());
    let LoginStep::Challenge(challenge) = accounts.login(&frank, password()).await.unwrap() else {
        panic!("an account with TOTP gets a challenge");
    };
    let reset = run(&ctx, &["auth", "totp", "reset"], &username(&frank))
        .await
        .unwrap();
    assert_eq!(reset.to_json(), json!({ "user": id, "reset": true }));
    assert!(accounts.totp(&principal.subject).await.unwrap().is_none());
    assert!(!accounts
        .consume_recovery_code(&principal.subject, &codes[0])
        .await
        .unwrap());
    let ended = accounts.verify(&challenge, &codes[0]).await.unwrap_err();
    assert_eq!(
        ended.code(),
        Some("invalid_login_challenge"),
        "the reset ends pending two-factor logins"
    );
    assert!(matches!(
        accounts.login(&frank, password()).await.unwrap(),
        LoginStep::Authenticated(_)
    ));

    let taken = run(
        &ctx,
        &["auth", "user", "create"],
        &username(&frank.to_uppercase()),
    )
    .await
    .unwrap_err();
    assert_eq!(
        (taken.status().as_u16(), taken.code()),
        (409, Some("username_taken")),
        "a taken username is refused before the password prompt"
    );
    password_from_stdin(running, url, &frank).await;
    create_from_stdin(running, url).await;
}
