//! `App::check_config` 与 `config check`：不启动任何 plugin 就一次列出全部配置错误。

use kxed::config::NameKind;
use kxed::net::{Tcp, TcpService};
use kxed::prelude::*;

mod cluster_consistent;

fn config(overrides: &[(&str, serde_json::Value)]) -> ConfigLoader {
    let mut loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .expect("override");
    for (path, value) in overrides {
        loader = loader.with_override(path, value).expect("override");
    }
    loader
}

#[test]
fn a_valid_configuration_passes_and_fingerprints_cluster_wide_keys() {
    let report = App::new().config(config(&[])).check_config();
    assert!(report.is_ok(), "{report}");
    let cluster_id = report
        .cluster_consistent
        .iter()
        .find(|(path, _)| path == "fabric.cluster.id")
        .expect("fabric.cluster.id is cluster-consistent");
    assert_eq!(cluster_id.1.len(), 16);
    assert!(
        report.to_string().starts_with("config check: PASS"),
        "{report}"
    );
}

#[test]
fn every_failure_is_listed_instead_of_stopping_at_the_first() {
    let report = App::new()
        .config(config(&[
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
            .config(config(&[(
                "fabric.cluster.id",
                serde_json::json!(cluster_id),
            )]))
            .check_config()
            .cluster_consistent
            .into_iter()
            .find(|(path, _)| path == "fabric.cluster.id")
            .map(|(_, fingerprint)| fingerprint)
    };
    assert_eq!(fingerprint("blue"), fingerprint("blue"));
    assert_ne!(fingerprint("blue"), fingerprint("green"));
}

fn placement_fingerprints(overrides: &[(&str, serde_json::Value)]) -> Vec<(String, String)> {
    App::new()
        .config(config(overrides))
        .check_config()
        .cluster_consistent
        .into_iter()
        .filter(|(path, _)| path.starts_with("residents.") || path.starts_with("fabric.placement."))
        .collect()
}

/// 放置相关的键逐个列出；省略与显式写出缺省值的进程指纹相同，改了其中一个键才不同。
#[test]
fn placement_keys_are_cluster_consistent_and_defaults_fingerprint_alike() {
    let omitted = placement_fingerprints(&[]);
    let keys: Vec<&str> = omitted.iter().map(|(path, _)| path.as_str()).collect();
    for key in [
        "residents.placement.lease_renew_interval",
        "residents.placement.lease_duration",
        "residents.placement.claim_grace",
        "residents.placement.release_timeout",
        "residents.placement.max_redirects",
        "residents.placement.claim_concurrency",
        "residents.call_timeout",
        "residents.capacity.instances",
        "fabric.placement.quorum",
        "fabric.placement.expected_nodes",
    ] {
        assert!(keys.contains(&key), "{key} missing from {keys:?}");
    }
    let explicit = placement_fingerprints(&[
        (
            "residents.placement.lease_duration",
            serde_json::json!("3s"),
        ),
        ("residents.call_timeout", serde_json::json!("7500ms")),
        ("residents.capacity.instances", serde_json::json!(16384)),
    ]);
    assert_eq!(omitted, explicit);
    let changed = placement_fingerprints(&[(
        "residents.placement.lease_duration",
        serde_json::json!("4s"),
    )]);
    assert_ne!(omitted, changed);
}

#[test]
fn default_resident_call_timeout_covers_leave_hold_window_without_hint() {
    let default_report = App::new().config(ConfigLoader::testing()).check_config();
    assert!(
        default_report.errors.is_empty(),
        "{:?}",
        default_report.errors
    );
    assert!(
        !default_report
            .hints
            .iter()
            .any(|hint| hint.contains("leave-hold window")),
        "default config must not warn on leave-hold window: {:?}",
        default_report.hints
    );

    let short_report = App::new()
        .config(
            ConfigLoader::testing()
                .with_override("residents.call_timeout", "5s")
                .unwrap(),
        )
        .check_config();
    assert!(short_report.errors.is_empty(), "{:?}", short_report.errors);
    assert!(
        short_report
            .hints
            .iter()
            .any(|hint| hint.contains("leave-hold window")),
        "explicit 5s call_timeout should still emit leave-hold hint: {:?}",
        short_report.hints
    );
}

#[derive(Serialize, Deserialize)]
struct ConfigCheckDerived;

#[task(max_input = 64, max_result = 64)]
impl NormalTask for ConfigCheckDerived {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct ConfigCheckExplicit;

#[task(max_input = 64, max_result = 64, name = "config_check::Explicit")]
impl NormalTask for ConfigCheckExplicit {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct ConfigCheckRenamed;

#[task(max_input = 64, max_result = 64, name = "config_check::Renamed", aliases = ["config_check::Old", "config_check::Older"])]
impl NormalTask for ConfigCheckRenamed {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn the_report_lists_declared_names_and_whether_they_are_derived() {
    let report = App::new().config(config(&[])).check_config();
    let derived = "ConfigCheckDerived";
    let find = |name: &str| {
        report
            .names
            .iter()
            .find(|declared| declared.kind == NameKind::Task && declared.name == name)
            .unwrap_or_else(|| panic!("{name} is listed: {report}"))
    };
    assert!(!find(derived).explicit);
    let explicit = find("config_check::Explicit");
    assert!(explicit.explicit);
    assert_eq!(
        find("config_check::Renamed").aliases,
        ["config_check::Old", "config_check::Older"]
    );
    let keys: Vec<_> = report
        .names
        .iter()
        .map(|declared| (declared.kind, declared.name))
        .collect();
    assert!(keys.is_sorted(), "{keys:?}");
    let text = report.to_string();
    for line in [
        format!("name: task {derived} derived\n"),
        "name: task config_check::Explicit explicit\n".to_owned(),
        "name: task config_check::Renamed explicit aliases=config_check::Old,config_check::Older\n"
            .to_owned(),
    ] {
        assert!(text.contains(&line), "{line:?} missing from {text}");
    }
}

/// 配置存在错误时仍完整输出声明名称表，使名称清单核验不依赖目标环境配置通过。
#[test]
fn names_are_listed_even_when_configuration_fails() {
    let report = App::new()
        .config(config(&[(
            "presence.max_owner_routes",
            serde_json::json!(0),
        )]))
        .check_config();
    assert!(!report.is_ok());
    assert!(
        report
            .names
            .iter()
            .any(|declared| declared.name == "config_check::Explicit"),
        "{report}"
    );
}

/// `config check` 是离线命令：退出码就是结论，`--json` 给出同一份报告，Task 存储文件不会被创建。
#[cfg(feature = "testing")]
#[tokio::test]
async fn config_check_exits_zero_or_ex_config_without_starting() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let database = directory.path().join("tasks.sqlite");
    for (surfaces, expected, status) in [("cache", 0, "PASS"), ("caches", 78, "FAIL")] {
        let loader = || {
            config(&[
                (
                    "tasks.storage.url",
                    serde_json::json!(format!("sqlite://{}?mode=rwc", database.display())),
                ),
                ("fabric.allow_process_local", serde_json::json!([surfaces])),
            ])
        };
        let text = App::new().config(loader()).call(["config", "check"]).await;
        assert_eq!(text.code, expected, "{surfaces}: {}", text.stdout);
        assert!(
            text.stdout.starts_with(&format!("config check: {status}")),
            "{surfaces}: {}",
            text.stdout
        );
        let json = App::new()
            .config(loader())
            .call(["config", "check", "--json"])
            .await;
        assert_eq!(json.code, expected, "{surfaces}: {}", json.stdout);
        let report: serde_json::Value =
            serde_json::from_str(&json.stdout).expect("one JSON report");
        assert_eq!(report["status"], status, "{report}");
        let listed = |key: &str| {
            report["cluster_consistent"]
                .as_array()
                .is_some_and(|entries| entries.iter().any(|entry| entry["key"] == key))
        };
        assert!(
            listed("residents.placement.lease_duration") && listed("fabric.placement.quorum"),
            "{report}"
        );
    }
    assert!(
        std::fs::read_dir(directory.path())
            .expect("directory")
            .next()
            .is_none(),
        "the check must not create the task database"
    );
}

/// 任一请求体上限低于 Livecell 上传上限时 start 必然失败：预检必须同样失败，正式启动才不会进入 crashloop。
#[cfg(all(feature = "livecell", feature = "security"))]
#[test]
fn upload_limits_above_a_body_limit_fail_the_check() {
    use kxed::plugins::{livecell::LivecellPlugin, security::SecurityPlugin};
    for (overrides, expected, reason) in [
        (vec![], None, "default limits agree"),
        (
            vec![("security.max_body_bytes", serde_json::json!(1_048_576))],
            Some("security max_body_bytes"),
            "lowered security body limit",
        ),
        (
            vec![("server.http.max_body_bytes", serde_json::json!(1_048_576))],
            Some("server.http.max_body_bytes"),
            "core body limit",
        ),
    ] {
        let report = App::new()
            .config(config(&overrides))
            .plugin(SecurityPlugin::new())
            .plugin(LivecellPlugin::new())
            .check_config();
        assert_eq!(report.is_ok(), expected.is_none(), "{reason}: {report}");
        if let Some(knob) = expected {
            assert!(report.to_string().contains(knob), "{reason}: {report}");
        }
    }
}

/// `templates.dir` 不存在时 start 必然失败，预检按同一判定失败。
#[cfg(feature = "templates")]
#[test]
fn a_missing_template_directory_fails_the_check() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let templates = directory.path().join("templates");
    let check = || {
        App::new()
            .config(config(&[(
                "templates.dir",
                serde_json::json!(templates.display().to_string()),
            )]))
            .plugin(kxed::plugins::templates::TemplatesPlugin::new())
            .check_config()
    };
    let report = check();
    assert!(!report.is_ok(), "{report}");
    assert!(report.to_string().contains("templates.dir"), "{report}");
    std::fs::create_dir(&templates).expect("templates directory");
    let report = check();
    assert!(report.is_ok(), "{report}");
}
