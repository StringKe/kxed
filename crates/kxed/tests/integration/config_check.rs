//! `App::check_config` 与 `KXED_CONFIG_CHECK`：不启动任何 plugin 就一次列出全部配置错误。

use kxed::prelude::*;
use kxed::{ConfigLoader, RuntimeConfig, CONFIG_CHECK_VARIABLE};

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

/// 环境变量触发的检查在子进程里跑：它打印报告后直接结束进程，退出码就是结论。
#[test]
fn the_check_variable_exits_zero_or_ex_config_without_starting() {
    const CHILD: &str = "KXED_TEST_CONFIG_CHECK_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let result = App::new().run_blocking();
        panic!("KXED_CONFIG_CHECK must exit before startup, got {result:?}");
    }
    let directory = tempfile::tempdir().expect("temporary directory");
    for (surfaces, expected) in [("cache", 0), ("caches", 78)] {
        let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
            .args([
                "--exact",
                "config_check::the_check_variable_exits_zero_or_ex_config_without_starting",
                "--nocapture",
            ])
            .current_dir(directory.path())
            .env(CHILD, "1")
            .env(CONFIG_CHECK_VARIABLE, "1")
            .env("KXED__FABRIC__ALLOW_PROCESS_LOCAL", surfaces)
            .output()
            .expect("spawn config check child");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(output.status.code(), Some(expected), "{stdout}");
        assert!(stdout.contains("config check: "), "{stdout}");
    }
    assert!(
        std::fs::read_dir(directory.path())
            .expect("directory")
            .next()
            .is_none(),
        "the check must not create the task database"
    );
}
