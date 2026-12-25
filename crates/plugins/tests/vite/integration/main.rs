//! 验证 `./app vite plugin` 的离线注册、`--rev`、原子写盘、`--check`、`-` 标准输出与 golden 逐字节比对。
//! 插件源码有意变更时用 `KXED_TEST_VITE_PLUGIN_BLESS=1 cargo test -p kxed-plugins --features vite --test vite_integration` 更新 golden。

use kxed_core::command::{
    CommandRegistration, CommandTier, Output, ParsedArgs, command_groups, command_registrations,
};
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::rpc::codegen::vite::{PLUGIN_REV, PLUGIN_SOURCE, plugin_rev, plugin_source};
use std::path::PathBuf;

fn golden_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/generated/kxed-vite.ts")
}

fn vite_plugin_registration() -> &'static CommandRegistration {
    command_registrations()
        .into_iter()
        .find(|registration| registration.path == ["vite", "plugin"])
        .expect("vite plugin command is registered")
}

async fn run_vite_plugin(args: &ParsedArgs) -> Result<Output, AppErr> {
    let registration = vite_plugin_registration();
    let parsed = (registration.parse)(args).expect("args parse");
    let ctx = AppCtx::new(AppState::default());
    (registration.check)(&*parsed, &ctx).await?;
    (registration.run)(parsed, ctx).await
}

#[test]
fn vite_group_and_offline_plugin_command_are_registered() {
    assert!(
        command_groups()
            .into_iter()
            .any(|group| group.path == "vite"),
        "vite command group is registered"
    );
    let registration = vite_plugin_registration();
    assert_eq!(
        registration.tier,
        CommandTier::Offline,
        "vite plugin must be offline"
    );
    assert!(
        registration.owners.is_empty(),
        "vite plugin must not require a runtime Plugin"
    );
}

#[tokio::test]
async fn rev_prints_embedded_revision_and_rejects_conflicting_args() {
    let mut args = ParsedArgs::new();
    args.set_flag("rev");
    let output = run_vite_plugin(&args).await.unwrap();
    assert!(!output.is_failed());
    assert_eq!(output.body(), &Output::text(PLUGIN_REV));
    assert_eq!(plugin_rev(), PLUGIN_REV);
    assert!(
        plugin_source().contains(PLUGIN_REV),
        "bundled plugin source should embed KXED_PLUGIN_REV ({PLUGIN_REV})"
    );

    let mut conflict_check = ParsedArgs::new();
    conflict_check.set_flag("rev");
    conflict_check.set_flag("check");
    assert!(run_vite_plugin(&conflict_check).await.is_err());

    let mut conflict_out = ParsedArgs::new();
    conflict_out.set_flag("rev");
    conflict_out.push("out", "kxed-vite.ts");
    assert!(run_vite_plugin(&conflict_out).await.is_err());
}

#[tokio::test]
async fn emit_writes_atomically_and_check_detects_drift() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("nested/kxed-vite.ts");

    let mut write_args = ParsedArgs::new();
    write_args.push("out", out.to_str().unwrap());
    let output = run_vite_plugin(&write_args).await.unwrap();
    assert!(!output.is_failed());
    assert_eq!(std::fs::read(&out).unwrap(), PLUGIN_SOURCE.as_bytes());

    let leftover: Vec<_> = std::fs::read_dir(out.parent().unwrap())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp-"))
        .collect();
    assert!(leftover.is_empty(), "unexpected temp files: {leftover:?}");

    let mut check_args = ParsedArgs::new();
    check_args.set_flag("check");
    check_args.push("out", out.to_str().unwrap());
    let matched = run_vite_plugin(&check_args).await.unwrap();
    assert!(!matched.is_failed());

    let drifted = format!("{PLUGIN_SOURCE}\n// drift\n");
    std::fs::write(&out, &drifted).unwrap();
    let failed = run_vite_plugin(&check_args).await.unwrap();
    assert!(failed.is_failed(), "drifted file must fail --check");
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        drifted,
        "--check must never modify the target file"
    );

    let missing = dir.path().join("missing.ts");
    let mut missing_args = ParsedArgs::new();
    missing_args.set_flag("check");
    missing_args.push("out", missing.to_str().unwrap());
    assert!(
        run_vite_plugin(&missing_args).await.unwrap().is_failed(),
        "missing file must fail --check"
    );
}

#[tokio::test]
async fn dash_writes_to_stdout_and_rejects_check_or_missing_out() {
    let mut stdout_args = ParsedArgs::new();
    stdout_args.push("out", "-");
    let output = run_vite_plugin(&stdout_args).await.unwrap();
    assert!(!output.is_failed());
    assert_eq!(output.body(), &Output::text(PLUGIN_SOURCE));

    let mut check_stdout = ParsedArgs::new();
    check_stdout.set_flag("check");
    check_stdout.push("out", "-");
    assert!(
        run_vite_plugin(&check_stdout).await.is_err(),
        "--check with `-` must return usage error"
    );

    let empty = ParsedArgs::new();
    assert!(
        run_vite_plugin(&empty).await.is_err(),
        "omitting out without --rev must return usage error"
    );
}

#[test]
fn bundled_plugin_matches_committed_golden_byte_for_byte() {
    let path = golden_path();
    if std::env::var_os("KXED_TEST_VITE_PLUGIN_BLESS").is_some() {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, PLUGIN_SOURCE.as_bytes()).unwrap();
    }
    let committed = std::fs::read(&path).unwrap_or_default();
    assert!(
        committed == PLUGIN_SOURCE.as_bytes(),
        "{} is stale; rerun with KXED_TEST_VITE_PLUGIN_BLESS=1 and review the diff",
        path.display()
    );
}

#[test]
fn bundled_plugin_exposes_multi_target_ssr_delivery_pwa_and_safety_types() {
    for expected in [
        "'tauri' | 'capacitor' | 'webview' | 'nsh'",
        "localDescribe?: string",
        "KxedSsrOptions",
        "KxedDeliveryOptions",
        "KxedPwaOptions",
        "KxedSafetyOptions",
        "virtual:kxed-pwa",
    ] {
        assert!(
            PLUGIN_SOURCE.contains(expected),
            "bundled kxed-vite.ts missing `{expected}`"
        );
    }
}
