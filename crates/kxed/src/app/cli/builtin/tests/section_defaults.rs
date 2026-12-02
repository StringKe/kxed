use super::super::config::{CHECK, SHOW};
use super::show::the_row;
use super::{call, json_of};
use crate::app::config_check_tests::runtime_with;
use crate::runtime::{RuntimeConfig, TaskStorageBackend};
use crate::App;
use kxed_core::command::ParsedArgs;
use kxed_core::ConfigLoader;
use serde_json::{json, Value};

async fn show_all(loader: ConfigLoader, namespace: &str) -> Value {
    let mut args = ParsedArgs::new();
    args.push("namespace", namespace).set_flag("all");
    json_of(&SHOW, App::new().config(loader), args).await
}

async fn check_json(loader: ConfigLoader) -> Value {
    let mut args = ParsedArgs::new();
    args.set_flag("json");
    let outcome = call(&CHECK, App::new().config(loader), args).await;
    assert_eq!(outcome.code, 0, "{:?}", outcome.output.to_json());
    outcome.output.to_json()
}

fn fingerprint_of(report: &Value, key: &str) -> String {
    report["cluster_consistent"]
        .as_array()
        .expect("cluster_consistent array")
        .iter()
        .find(|entry| entry["key"] == key)
        .and_then(|entry| entry["fingerprint"].as_str())
        .unwrap_or_else(|| panic!("missing cluster_consistent entry for {key}: {report}"))
        .to_owned()
}

fn runtime_task_namespace(loader: ConfigLoader) -> String {
    let repository = loader.load().expect("load repository");
    let runtime = RuntimeConfig::from_repository(repository).expect("runtime config");
    match runtime.into_parts().task_storage {
        #[cfg(feature = "task-sql")]
        TaskStorageBackend::Sql(config) | TaskStorageBackend::Business(config) => config.namespace,
        _ => panic!("unexpected task storage backend"),
    }
}

/// 正常路径：`with_section_default` 在运行期、`config show --all` 与 `cluster_consistent` 指纹三处一致生效。
#[tokio::test]
async fn section_default_matches_across_runtime_show_all_and_cluster_fingerprint() {
    let baseline = runtime_with(&[]);
    let overridden = runtime_with(&[])
        .with_section_default("tasks.storage.namespace", "alt")
        .unwrap();

    // 不带 `--all` 时，仅通过 `with_section_default` 设置的未显式键不会作为已配置项展示。
    let mut configured_only = ParsedArgs::new();
    configured_only.push("namespace", "tasks.storage.namespace");
    let without_all = json_of(
        &SHOW,
        App::new().config(overridden.clone()),
        configured_only,
    )
    .await;
    assert_eq!(without_all, json!([]));

    // 1. 运行期读取
    assert_eq!(runtime_task_namespace(baseline.clone()), "kxed");
    assert_eq!(runtime_task_namespace(overridden.clone()), "alt");

    // 2. `config show --all`
    let shown = show_all(overridden.clone(), "tasks.storage.namespace").await;
    assert_eq!(the_row(&shown, "tasks.storage.namespace")["value"], "alt");

    // 3. `config check --json` 中的 `cluster_consistent` 指纹
    let baseline_report = check_json(baseline).await;
    let overridden_report = check_json(overridden).await;
    let explicit_same_report =
        check_json(runtime_with(&[("tasks.storage.namespace", json!("alt"))])).await;
    let baseline_fp = fingerprint_of(&baseline_report, "tasks.storage.namespace");
    let overridden_fp = fingerprint_of(&overridden_report, "tasks.storage.namespace");
    let explicit_same_fp = fingerprint_of(&explicit_same_report, "tasks.storage.namespace");
    assert_ne!(baseline_fp, overridden_fp);
    // 相同有效值来自 `with_section_default` 与显式配置时指纹完全相同。
    assert_eq!(overridden_fp, explicit_same_fp);
    assert_eq!(
        overridden_fp,
        blake3::hash(b"alt").to_hex()[..16].to_owned()
    );
}

/// 反例：显式配置覆盖 `with_section_default` 时三处均以显式配置为准；不同 `section_default` 产生不同集群指纹。
#[tokio::test]
async fn explicit_config_overrides_section_default_and_distinct_defaults_change_fingerprint() {
    let explicit = runtime_with(&[("tasks.storage.namespace", json!("explicit"))])
        .with_section_default("tasks.storage.namespace", "alt")
        .unwrap();

    assert_eq!(runtime_task_namespace(explicit.clone()), "explicit");
    let shown = show_all(explicit.clone(), "tasks.storage.namespace").await;
    assert_eq!(
        the_row(&shown, "tasks.storage.namespace")["value"],
        "explicit"
    );
    let explicit_report = check_json(explicit).await;
    assert_eq!(
        fingerprint_of(&explicit_report, "tasks.storage.namespace"),
        blake3::hash(b"explicit").to_hex()[..16].to_owned()
    );

    let alpha = runtime_with(&[])
        .with_section_default("tasks.storage.namespace", "alpha")
        .unwrap();
    let beta = runtime_with(&[])
        .with_section_default("tasks.storage.namespace", "beta")
        .unwrap();
    let alpha_fp = fingerprint_of(&check_json(alpha).await, "tasks.storage.namespace");
    let beta_fp = fingerprint_of(&check_json(beta).await, "tasks.storage.namespace");
    assert_ne!(alpha_fp, beta_fp);
}

/// 经 `with_section_default` 提供的敏感键或含密码连接串在 `config show --all` 中仍必须脱敏。
#[tokio::test]
async fn section_default_secrets_stay_redacted_in_config_show_all() {
    let loader = runtime_with(&[])
        .with_section_default("show_outer.inner.material", "sentinel-default-secret")
        .unwrap()
        .with_section_default(
            "tasks.storage.url",
            "postgres://kxed:sentinel-default-pass@db/kxed",
        )
        .unwrap();

    let inner = show_all(loader.clone(), "show_outer.inner").await;
    let inner_text = inner.to_string();
    assert!(!inner_text.contains("sentinel-default-secret"), "{inner}");
    assert_eq!(
        the_row(&inner, "show_outer.inner.material")["value"],
        "<redacted>"
    );

    // 显式配置的 `tasks.storage.url` 存在时被 `runtime_with` 覆盖，这里用不含显式配置的 loader 验证 `section_default` 脱敏。
    let clean = ConfigLoader::testing()
        .with_section_default(
            "tasks.storage.url",
            "postgres://kxed:sentinel-default-pass@db/kxed",
        )
        .unwrap()
        .with_section_default(
            "show_outer.label",
            "postgres://kxed:sentinel-default-pass@db/kxed",
        )
        .unwrap();
    let storage = show_all(clean.clone(), "tasks.storage.url").await;
    let storage_text = storage.to_string();
    assert!(!storage_text.contains("sentinel-default-pass"), "{storage}");
    assert_eq!(
        the_row(&storage, "tasks.storage.url")["value"],
        "<redacted>"
    );

    let outer = show_all(clean, "show_outer.label").await;
    let outer_text = outer.to_string();
    assert!(!outer_text.contains("sentinel-default-pass"), "{outer}");
    assert_eq!(
        the_row(&outer, "show_outer.label")["value"],
        "postgres://kxed:<redacted>@db/kxed"
    );
}

#[derive(serde::Deserialize)]
struct OwnedSection {
    #[serde(default, rename = "mode")]
    _mode: String,
}

impl kxed_core::ConfigSection for OwnedSection {
    const NAMESPACE: &'static str = "show_owned_default";

    fn defaults() -> Value {
        json!({ "mode": "compiled" })
    }
}

struct OwnedSectionPlugin;
impl crate::plugin::Plugin for OwnedSectionPlugin {}

kxed_core::config_section!(OwnedSection, owners = [OwnedSectionPlugin]);

/// 未注册 owner 的非活跃 section 即使有 `with_section_default` 也不出现在 `show --all`；注册为活跃 section 后展示叠加默认值。
#[tokio::test]
async fn section_default_in_show_all_respects_active_section_ownership() {
    let loader = runtime_with(&[])
        .with_section_default("show_owned_default.mode", "custom")
        .unwrap();

    let inactive = show_all(loader.clone(), "show_owned_default").await;
    assert_eq!(inactive, json!([]));

    let mut args = ParsedArgs::new();
    args.push("namespace", "show_owned_default").set_flag("all");
    let active = json_of(
        &SHOW,
        App::new().config(loader).plugin(OwnedSectionPlugin),
        args,
    )
    .await;
    assert_eq!(
        the_row(&active, "show_owned_default.mode")["value"],
        "custom"
    );
}
