//! `AuthPlugin` 变更类 CLI 会话命令的 `--dry-run` 零副作用单测。

use crate::auth::{AlwaysValidSession, AppCtxAuth, AuthPlugin, AuthPrincipal, LoginOptions};
use crate::seaorm::SeaOrmPlugin;
use kxed_core::command::{command_registrations, CommandRegistration, Output, ParsedArgs};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppCtx, AppErr};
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

async fn boot(url: &str) -> RunningPluginHarness {
    PluginHarness::new()
        .config_override("database.url", url)
        .plugin(SeaOrmPlugin::new())
        .plugin(AuthPlugin::new().with_database(AlwaysValidSession))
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
async fn auth_session_dry_run_commands_make_zero_mutations() {
    let dir = scratch();
    let url = format!("sqlite://{}?mode=rwc", dir.join("auth.sqlite").display());
    let mut running = boot(&url).await;
    let ctx = running.app();
    let sessions = ctx.auth_sessions().unwrap();
    let principal = AuthPrincipal::new("1");

    let t1 = sessions
        .issue_token(principal.clone(), device_opts("laptop"))
        .await
        .unwrap();
    let t2 = sessions
        .issue_token(principal.clone(), device_opts("phone"))
        .await
        .unwrap();

    // auth session revoke --dry-run（按设备与按 session 均不撤销）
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

    // auth session prune --dry-run（零删除）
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
