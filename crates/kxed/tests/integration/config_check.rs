//! `App::check_config` 与 `KXED_CONFIG_CHECK`：不启动任何 plugin 就一次列出全部配置错误。

use kxed::prelude::*;
use kxed::{ConfigLoader, IdentityKind, RuntimeConfig, CONFIG_CHECK_VARIABLE};

fn runtime_config(overrides: &[(&str, serde_json::Value)]) -> RuntimeConfig {
    let mut loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .expect("override");
    for (path, value) in overrides {
        loader = loader.with_override(path, value).expect("override");
    }
    RuntimeConfig::from_repository(loader.load().expect("repository")).expect("runtime config")
}

#[test]
fn a_valid_configuration_passes_and_fingerprints_cluster_wide_keys() {
    let report = App::new()
        .runtime_config(runtime_config(&[]))
        .check_config();
    assert!(report.is_ok(), "{report}");
    let cluster_id = report
        .cluster_consistent
        .iter()
        .find(|(path, _)| path == "fabric.cluster_id")
        .expect("fabric.cluster_id is cluster-consistent");
    assert_eq!(cluster_id.1.len(), 16);
    assert!(
        report.to_string().starts_with("config check: PASS"),
        "{report}"
    );
}

#[test]
fn every_failure_is_listed_instead_of_stopping_at_the_first() {
    let report = App::new()
        .runtime_config(runtime_config(&[
            (
                "server.tcp.listeners.gmae.bind",
                serde_json::json!("127.0.0.1:0"),
            ),
            ("presence.max_owner_routes", serde_json::json!(0)),
        ]))
        .tcp(
            "game",
            TcpService::new(|_socket: Tcp| async move { Ok(()) }),
        )
        .check_config();
    assert!(!report.is_ok());
    let text = report.to_string();
    assert!(text.starts_with("config check: FAIL"), "{text}");
    assert!(text.contains("server.tcp.listeners.gmae"), "{text}");
    assert!(text.contains("max_owner_routes"), "{text}");
}

#[test]
fn the_same_cluster_id_yields_the_same_fingerprint() {
    let fingerprint = |cluster_id: &str| {
        App::new()
            .runtime_config(runtime_config(&[(
                "fabric.cluster_id",
                serde_json::json!(cluster_id),
            )]))
            .check_config()
            .cluster_consistent
            .into_iter()
            .find(|(path, _)| path == "fabric.cluster_id")
            .map(|(_, fingerprint)| fingerprint)
    };
    assert_eq!(fingerprint("blue"), fingerprint("blue"));
    assert_ne!(fingerprint("blue"), fingerprint("green"));
}

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64)]
struct ConfigCheckDerived;

impl NormalTask for ConfigCheckDerived {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, identity = "config_check::Explicit", version = 2)]
struct ConfigCheckExplicit;

impl NormalTask for ConfigCheckExplicit {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, identity = "config_check::Renamed", aliases = ["config_check::Old", "config_check::Older"])]
struct ConfigCheckRenamed;

impl NormalTask for ConfigCheckRenamed {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn the_report_lists_declared_identities_and_whether_they_are_derived() {
    let report = App::new()
        .runtime_config(runtime_config(&[]))
        .check_config();
    let derived = concat!(env!("CARGO_CRATE_NAME"), "::ConfigCheckDerived");
    let find = |identity: &str| {
        report
            .identities
            .iter()
            .find(|declared| declared.kind == IdentityKind::Task && declared.identity == identity)
            .unwrap_or_else(|| panic!("{identity} is listed: {report}"))
    };
    assert!(!find(derived).explicit);
    let explicit = find("config_check::Explicit");
    assert!(explicit.explicit);
    assert_eq!(explicit.version, 2);
    assert_eq!(
        find("config_check::Renamed").aliases,
        ["config_check::Old", "config_check::Older"]
    );
    let keys: Vec<_> = report
        .identities
        .iter()
        .map(|declared| (declared.kind, declared.identity))
        .collect();
    assert!(keys.is_sorted(), "{keys:?}");
    let text = report.to_string();
    for line in [
        format!("identity: task {derived} v1 derived\n"),
        "identity: task config_check::Explicit v2 explicit\n".to_owned(),
        "identity: task config_check::Renamed v1 explicit aliases=config_check::Old,config_check::Older\n".to_owned(),
    ] {
        assert!(text.contains(&line), "{line:?} missing from {text}");
    }
}

/// 配置有错误时 identity 仍然列出，新旧 binary 的对比不依赖目标环境的配置正确。
#[test]
fn identities_are_listed_even_when_configuration_fails() {
    let report = App::new()
        .runtime_config(runtime_config(&[(
            "presence.max_owner_routes",
            serde_json::json!(0),
        )]))
        .check_config();
    assert!(!report.is_ok());
    assert!(
        report
            .identities
            .iter()
            .any(|declared| declared.identity == "config_check::Explicit"),
        "{report}"
    );
}

const CHILD: &str = "KXED_TEST_CONFIG_CHECK_CHILD";

/// 子进程以 `KXED_CONFIG_CHECK=1` 重跑同名用例：它打印报告后直接结束进程，退出码就是结论。
fn check_in_child(
    test: &str,
    directory: &std::path::Path,
    env: &[(&str, &str)],
) -> (Option<i32>, String) {
    let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
        .args(["--exact", &format!("config_check::{test}"), "--nocapture"])
        .current_dir(directory)
        .env(CHILD, "1")
        .env(CONFIG_CHECK_VARIABLE, "1")
        .envs(env.iter().copied())
        .output()
        .expect("spawn config check child");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(stdout.contains("config check: "), "{stdout}");
    (output.status.code(), stdout)
}

fn run_child(app: App) -> ! {
    let result = app.run_blocking();
    panic!("KXED_CONFIG_CHECK must exit before startup, got {result:?}");
}

#[test]
fn the_check_variable_exits_zero_or_ex_config_without_starting() {
    if std::env::var_os(CHILD).is_some() {
        run_child(App::new());
    }
    let directory = tempfile::tempdir().expect("temporary directory");
    for (surfaces, expected) in [("cache", 0), ("caches", 78)] {
        let (code, stdout) = check_in_child(
            "the_check_variable_exits_zero_or_ex_config_without_starting",
            directory.path(),
            &[("KXED__FABRIC__ALLOW_PROCESS_LOCAL", surfaces)],
        );
        assert_eq!(code, Some(expected), "{stdout}");
    }
    assert!(
        std::fs::read_dir(directory.path())
            .expect("directory")
            .next()
            .is_none(),
        "the check must not create the task database"
    );
}

/// Security 与 Livecell 的默认值组合在 start 必然失败：预检必须同样以 78 退出，正式启动才不会进入 crashloop。
#[cfg(all(feature = "livecell", feature = "security"))]
#[test]
fn upload_limits_above_a_body_limit_fail_the_check() {
    use kxed::plugins::{livecell::LivecellPlugin, security::SecurityPlugin};
    if std::env::var_os(CHILD).is_some() {
        run_child(
            App::new()
                .plugin(SecurityPlugin::new())
                .plugin(LivecellPlugin::new()),
        );
    }
    let directory = tempfile::tempdir().expect("temporary directory");
    let raised = ("KXED__SECURITY__BODY_LIMIT_BYTES", "2097152");
    for (env, expected, reason) in [
        (
            vec![],
            Some("security body_limit_bytes"),
            "default security body limit",
        ),
        (
            vec![raised, ("KXED__SERVER__HTTP__MAX_BODY_BYTES", "1048576")],
            Some("server.http.max_body_bytes"),
            "core body limit",
        ),
        (vec![raised], None, "raised security body limit"),
    ] {
        let (code, stdout) = check_in_child(
            "upload_limits_above_a_body_limit_fail_the_check",
            directory.path(),
            &env,
        );
        assert_eq!(
            code,
            Some(if expected.is_some() { 78 } else { 0 }),
            "{reason}: {stdout}"
        );
        if let Some(knob) = expected {
            assert!(stdout.contains(knob), "{reason}: {stdout}");
        }
    }
}

/// `templates.dir` 不存在时 start 必然失败，预检按同一判定以 78 退出。
#[cfg(feature = "templates")]
#[test]
fn a_missing_template_directory_fails_the_check() {
    if std::env::var_os(CHILD).is_some() {
        run_child(App::new().plugin(kxed::plugins::templates::TemplatesPlugin::new()));
    }
    let directory = tempfile::tempdir().expect("temporary directory");
    let test = "a_missing_template_directory_fails_the_check";
    let (code, stdout) = check_in_child(test, directory.path(), &[]);
    assert_eq!(code, Some(78), "{stdout}");
    assert!(stdout.contains("templates.dir"), "{stdout}");
    std::fs::create_dir(directory.path().join("templates")).expect("templates directory");
    let (code, stdout) = check_in_child(test, directory.path(), &[]);
    assert_eq!(code, Some(0), "{stdout}");
}
