//! `AuthPlugin` 全部变更类 CLI 命令的 `--dry-run` 零副作用单测。

use crate::auth::{AppCtxAuth, AuthPlugin, LoginOptions, LoginStep, TotpAccounts, TotpSecret};
use crate::seaorm::SeaOrmPlugin;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::command::{command_registrations, CommandRegistration, Output, ParsedArgs};
use kxed_core::crypto::MIN_APP_KEY_BYTES;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppCtx, AppErr, SecretString};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

fn registration(path: &[&str]) -> &'static CommandRegistration {
    command_registrations()
        .into_iter()
        .find(|reg| reg.path == path)
        .unwrap_or_else(|| panic!("{path:?} is declared"))
}

async fn run(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Result<Output, AppErr> {
    let reg = registration(path);
    let parsed = (reg.parse)(args).unwrap();
    (reg.check)(&*parsed, ctx).await?;
    (reg.run)(parsed, ctx.clone()).await
}

fn key_b64(seed: u8) -> String {
    STANDARD.encode(std::array::from_fn::<u8, MIN_APP_KEY_BYTES, _>(|i| {
        seed.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
    }))
}

fn scratch() -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "kxed-auth-dry-{}-{nanos}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir(&dir).unwrap();
    dir
}

async fn boot(url: &str, current: u8, previous: &[u8]) -> RunningPluginHarness {
    let prev: Vec<String> = previous.iter().copied().map(key_b64).collect();
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override("app.key", key_b64(current))
        .config_override("app.previous_keys", prev)
        .config_override("auth.password.hash_memory_kib", 8)
        .config_override("auth.password.hash_iterations", 1)
        .config_override("auth.password.hash_parallelism", 1)
        .plugin(SeaOrmPlugin::new())
        .plugin(AuthPlugin::new().with_accounts())
        .boot()
        .await
        .unwrap()
}

fn dry_args(pairs: &[(&'static str, &str)]) -> ParsedArgs {
    let mut args = ParsedArgs::new();
    for &(k, v) in pairs {
        args.push(k, v);
    }
    args.set_flag("dry_run");
    args
}

fn device_opts(device: &str) -> LoginOptions {
    LoginOptions {
        device: device.to_owned(),
        abilities: vec!["read".to_owned()],
        ..LoginOptions::default()
    }
}

#[tokio::test]
async fn auth_user_and_session_dry_run_commands_make_zero_mutations() {
    let dir = scratch();
    let url = format!("sqlite://{}?mode=rwc", dir.join("auth.sqlite").display());
    let mut running = boot(&url, 7, &[]).await;
    let ctx = running.app();
    let accounts = ctx.accounts().unwrap();

    // 1. auth user create --dry-run（跳过密码输入，不建号）
    let out = run(
        ctx,
        &["auth", "user", "create"],
        &dry_args(&[("username", "Alice")]),
    )
    .await
    .unwrap();
    assert_eq!(
        out.to_json(),
        json!({ "dry_run": true, "action": "would_create", "username": "alice" })
    );
    assert!(accounts.find_by_username("alice").await.unwrap().is_none());

    // 真实注册 alice 并签发两条 token 会话用于后续验证
    let pw = SecretString::from("correct horse battery");
    let principal = accounts.register("alice", pw.clone()).await.unwrap();
    let uid: i64 = principal.subject.parse().unwrap();
    let sessions = accounts.auth_sessions();
    let t1 = sessions
        .issue_token(principal.clone(), device_opts("laptop"))
        .await
        .unwrap();
    let t2 = sessions
        .issue_token(principal.clone(), device_opts("phone"))
        .await
        .unwrap();

    let conflict = run(
        ctx,
        &["auth", "user", "create"],
        &dry_args(&[("username", "alice")]),
    )
    .await
    .unwrap_err();
    assert_eq!(conflict.code(), Some("username_taken"));

    // 2. auth user password --dry-run（不读密码、不改密、不断会话）
    let out = run(
        ctx,
        &["auth", "user", "password"],
        &dry_args(&[("username", "alice")]),
    )
    .await
    .unwrap();
    assert_eq!(
        out.to_json(),
        json!({ "dry_run": true, "action": "would_reset_password", "user": uid, "username": "alice" })
    );
    assert!(matches!(
        accounts.login("alice", pw.clone()).await.unwrap(),
        LoginStep::Authenticated(_)
    ));

    // 3. auth user disable / enable --dry-run（状态不变）
    let out = run(
        ctx,
        &["auth", "user", "disable"],
        &dry_args(&[("username", "alice")]),
    )
    .await
    .unwrap();
    assert_eq!(
        out.to_json(),
        json!({
            "dry_run": true, "action": "would_disable",
            "user": uid, "username": "alice", "disabled": true, "changed": true
        })
    );
    assert!(!accounts.find_by_id(uid).await.unwrap().unwrap().disabled);

    let out = run(
        ctx,
        &["auth", "user", "enable"],
        &dry_args(&[("username", "alice")]),
    )
    .await
    .unwrap();
    assert_eq!(out.to_json()["action"], "would_enable");
    assert_eq!(out.to_json()["changed"], false);

    // 4. auth user delete --dry-run（账户仍在）
    let out = run(
        ctx,
        &["auth", "user", "delete"],
        &dry_args(&[("username", "alice")]),
    )
    .await
    .unwrap();
    assert_eq!(
        out.to_json(),
        json!({ "dry_run": true, "action": "would_delete", "user": uid, "username": "alice", "totp": false })
    );
    assert!(accounts.find_by_id(uid).await.unwrap().is_some());

    // 5. auth session revoke --dry-run（按设备与全量均不撤销）
    let out = run(
        ctx,
        &["auth", "session", "revoke"],
        &dry_args(&[("subject", &principal.subject), ("device", "laptop")]),
    )
    .await
    .unwrap();
    assert_eq!(out.to_json()["dry_run"], true);
    assert_eq!(out.to_json()["action"], "would_revoke");
    assert_eq!(out.to_json()["scope"], "device");
    assert_eq!(out.to_json()["would_revoke"], 1);
    assert_eq!(
        sessions.sessions(&principal.subject).await.unwrap().len(),
        2
    );

    let out = run(
        ctx,
        &["auth", "session", "revoke"],
        &dry_args(&[("subject", &principal.subject), ("session", &t1.session.id)]),
    )
    .await
    .unwrap();
    assert_eq!(out.to_json()["would_revoke"], 1);
    assert!(sessions.session(&t1.session.id).await.unwrap().is_some());
    assert!(sessions.session(&t2.session.id).await.unwrap().is_some());

    // 6. auth session prune --dry-run（零删除）
    let out = run(ctx, &["auth", "session", "prune"], &dry_args(&[]))
        .await
        .unwrap();
    assert_eq!(out.to_json()["dry_run"], true);
    assert_eq!(out.to_json()["action"], "would_prune");
    assert_eq!(
        sessions.sessions(&principal.subject).await.unwrap().len(),
        2
    );

    running.shutdown().await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn auth_totp_reset_and_rekey_dry_run_scan_without_mutating_database() {
    let dir = scratch();
    let url = format!("sqlite://{}?mode=rwc", dir.join("rekey.sqlite").display());
    let pw = SecretString::from("correct horse battery");

    // 先用旧密钥 7 绑定 u_old 的 TOTP，用密钥 9 绑定 u_unreadable 的 TOTP
    let mut old_run = boot(&url, 7, &[]).await;
    let old_acc = old_run.app().accounts().unwrap();
    let old_subj = old_acc
        .register("olduser", pw.clone())
        .await
        .unwrap()
        .subject;
    let u_old: i64 = old_subj.parse().unwrap();
    old_acc
        .enable_totp(&old_subj, &TotpSecret::generate().unwrap(), 1, vec![])
        .await
        .unwrap();
    let old_cipher = old_acc
        .find_by_id(u_old)
        .await
        .unwrap()
        .unwrap()
        .totp_secret
        .unwrap();
    old_run.shutdown().await.unwrap();

    let mut alien_run = boot(&url, 9, &[]).await;
    let alien_acc = alien_run.app().accounts().unwrap();
    let bad_subj = alien_acc
        .register("baduser", pw.clone())
        .await
        .unwrap()
        .subject;
    alien_acc
        .enable_totp(&bad_subj, &TotpSecret::generate().unwrap(), 1, vec![])
        .await
        .unwrap();
    alien_run.shutdown().await.unwrap();

    // 轮换到新密钥 8（previous_keys = [7]），再绑定一个 u_cur
    let mut cur_run = boot(&url, 8, &[7]).await;
    let ctx = cur_run.app();
    let cur_acc = ctx.accounts().unwrap();
    let cur_subj = cur_acc.register("curuser", pw).await.unwrap().subject;
    cur_acc
        .enable_totp(&cur_subj, &TotpSecret::generate().unwrap(), 1, vec![])
        .await
        .unwrap();

    // auth totp reset --dry-run 不清除 TOTP
    let reset_out = run(
        ctx,
        &["auth", "totp", "reset"],
        &dry_args(&[("username", "olduser")]),
    )
    .await
    .unwrap();
    assert_eq!(
        reset_out.to_json(),
        json!({
            "dry_run": true,
            "action": "would_reset_totp",
            "user": u_old,
            "username": "olduser",
            "totp": true
        })
    );
    assert!(cur_acc
        .find_by_id(u_old)
        .await
        .unwrap()
        .unwrap()
        .totp_secret
        .is_some());

    // auth totp rekey --dry-run 精确统计 would_rekey / up_to_date / unreadable 且不改写密文
    let rekey_out = run(ctx, &["auth", "totp", "rekey"], &dry_args(&[]))
        .await
        .unwrap();
    assert_eq!(
        rekey_out.to_json(),
        json!({
            "dry_run": true,
            "action": "would_rekey_totp",
            "would_rekey": 1,
            "up_to_date": 1,
            "unreadable": 1
        })
    );
    assert_eq!(
        cur_acc
            .find_by_id(u_old)
            .await
            .unwrap()
            .unwrap()
            .totp_secret
            .unwrap(),
        old_cipher,
        "dry-run must not rewrite TOTP ciphertext"
    );

    cur_run.shutdown().await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
