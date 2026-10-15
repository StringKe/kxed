//! `auth user` 与 `auth totp` 命令经分发器的同一次序（先 `check` 再命令体）作用于账户表；`auth user create` 与 `auth user password` 的命令体读 stdin，这里只跑前者的 `check`，读法由 `prompt_password` 的单测覆盖读法。

use super::{accounts, password, unique};
use crate::{
    hash_recovery_code, recovery_codes, AccountLogin, AuthSessions, LoginOptions,
    SecondFactorAccounts, TotpAccounts, TotpSecret,
};
use kxed_core::command::{command_decls, Output, ParsedArgs};
use kxed_core::testing::RunningPluginHarness;
use kxed_core::{AppCtx, AppErr, ExposeSecret};
use serde_json::json;

pub(super) async fn run(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Result<Output, AppErr> {
    let decl = command_decls()
        .into_iter()
        .find(|decl| decl.path == path)
        .unwrap_or_else(|| panic!("{path:?} is declared"));
    let parsed = (decl.parse)(args).unwrap();
    (decl.check)(&*parsed, ctx).await?;
    (decl.run)(parsed, ctx.clone()).await
}

pub(super) fn username(name: &str) -> ParsedArgs {
    let mut args = ParsedArgs::new();
    args.push("username", name);
    args
}

pub(super) async fn contract(running: &RunningPluginHarness) {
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
    let AccountLogin::Challenge(pending) = accounts.login(&frank, password()).await.unwrap() else {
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
    assert_ne!(
        accounts.security_stamp(&principal.subject).await.unwrap(),
        pending.security_stamp,
        "the reset ends pending two-factor logins"
    );
    assert!(matches!(
        accounts.login(&frank, password()).await.unwrap(),
        AccountLogin::Authenticated(_)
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
}
