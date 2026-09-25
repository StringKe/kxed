use super::{ConfigLoader, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
struct ToggleConfig {
    enabled: bool,
    label: String,
}

impl ConfigSection for ToggleConfig {
    const NAMESPACE: &'static str = "toggle";

    fn defaults() -> Value {
        json!({ "enabled": false, "label": "compiled" })
    }
}

#[test]
fn coerced_values_keep_the_section_readable() {
    let repository = ConfigLoader::testing()
        .with_override("toggle.enabled", 1)
        .unwrap()
        .load()
        .unwrap();
    let section = repository.section::<ToggleConfig>().unwrap();
    assert!(section.enabled);
    assert_eq!(section.label, "compiled");
}

#[test]
fn coerced_values_do_not_disable_unknown_field_rejection() {
    let repository = ConfigLoader::testing()
        .with_override("toggle.enabled", 1)
        .unwrap()
        .with_override("toggle.labell", "typo")
        .unwrap()
        .load()
        .unwrap();
    let error = repository.section::<ToggleConfig>().unwrap_err();
    assert!(error.to_string().contains("labell"), "{error}");
}

#[test]
fn coerced_values_do_not_disable_validation_errors() {
    let repository = ConfigLoader::testing()
        .with_override("toggle.enabled", "not-a-bool")
        .unwrap()
        .load()
        .unwrap();
    let error = repository.section::<ToggleConfig>().unwrap_err();
    assert!(error.to_string().contains("toggle"), "{error}");
}

/// 拼错第一段的配置不属于任何 schema，section 内部的 unknown-field fail-closed 看不见它。
#[test]
fn namespaces_without_a_schema_owner_are_reported() {
    let repository = ConfigLoader::testing()
        .with_override("toggle.enabled", true)
        .unwrap()
        .with_override("servr.http.bind", "0.0.0.0:1")
        .unwrap()
        .load()
        .unwrap();

    repository.section::<ToggleConfig>().unwrap();
    let unclaimed = repository.unclaimed_namespaces();

    assert!(unclaimed.contains(&"servr".to_string()), "{unclaimed:?}");
    assert!(!unclaimed.contains(&"toggle".to_string()), "{unclaimed:?}");
}

#[derive(Debug, Deserialize)]
struct MailConfig {
    host: String,
}

impl ConfigSection for MailConfig {
    const NAMESPACE: &'static str = "plugins.mail";
}

#[test]
fn a_dotted_namespace_claims_only_its_own_subtree() {
    let repository = ConfigLoader::testing()
        .with_override("plugins.mail.host", "smtp.internal")
        .unwrap()
        .with_override("plugins.mial.host", "typo")
        .unwrap()
        .with_override("plugins.cache", 64)
        .unwrap()
        .load()
        .unwrap();

    assert_eq!(
        repository.section::<MailConfig>().unwrap().host,
        "smtp.internal"
    );
    assert_eq!(
        repository.unclaimed_namespaces(),
        ["plugins.cache", "plugins.mial"]
    );
}
