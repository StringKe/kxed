use super::super::{ConfigLoader, ConfigSection};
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
fn text_and_integers_keep_the_section_readable() {
    let repository = ConfigLoader::testing()
        .with_override("toggle.enabled", "on")
        .unwrap()
        .with_override("toggle.label", 10)
        .unwrap()
        .load()
        .unwrap();
    let section = repository.config::<ToggleConfig>().unwrap();
    assert!(section.enabled);
    assert_eq!(section.label, "10");
}

#[test]
fn a_section_default_replaces_the_compiled_default_but_not_a_configured_value() {
    let loader = ConfigLoader::testing()
        .with_section_default("toggle.label", "test")
        .unwrap();
    let repository = loader.clone().load().unwrap();
    assert!(!repository.contains("toggle.label").unwrap());
    assert_eq!(repository.config::<ToggleConfig>().unwrap().label, "test");
    let repository = loader
        .with_default("toggle.label", "configured")
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        repository.config::<ToggleConfig>().unwrap().label,
        "configured"
    );
}

#[derive(Debug, Deserialize)]
struct ListConfig {
    #[serde(default)]
    items: Vec<String>,
}

impl ConfigSection for ListConfig {
    const NAMESPACE: &'static str = "list";

    fn defaults() -> Value {
        json!({ "items": [] })
    }
}

#[test]
fn a_section_of_empty_collections_loads_when_unconfigured() {
    let repository = ConfigLoader::testing().load().unwrap();
    assert!(repository.config::<ListConfig>().unwrap().items.is_empty());
    let repository = ConfigLoader::testing()
        .with_override("list.item", "typo")
        .unwrap()
        .load()
        .unwrap();
    let error = repository.config::<ListConfig>().unwrap_err();
    assert!(error.to_string().contains("item"), "{error}");
}

#[test]
fn parsed_text_does_not_disable_unknown_field_rejection() {
    let repository = ConfigLoader::testing()
        .with_override("toggle.enabled", "1")
        .unwrap()
        .with_override("toggle.labell", "typo")
        .unwrap()
        .load()
        .unwrap();
    let error = repository.config::<ToggleConfig>().unwrap_err();
    assert!(error.to_string().contains("labell"), "{error}");
}

#[test]
fn unparseable_text_names_the_key_without_echoing_the_value() {
    let repository = ConfigLoader::testing()
        .with_override("toggle.enabled", "not-a-bool")
        .unwrap()
        .load()
        .unwrap();
    let error = repository.config::<ToggleConfig>().unwrap_err().to_string();
    assert!(error.contains("`toggle.enabled`"), "{error}");
    assert!(error.contains("a boolean"), "{error}");
    assert!(!error.contains("not-a-bool"), "{error}");
}

#[derive(Debug, Deserialize)]
struct LimitsConfig {
    port: u16,
    ratio: f64,
    enabled: bool,
    ports: Vec<u16>,
}

impl ConfigSection for LimitsConfig {
    const NAMESPACE: &'static str = "limits";

    fn defaults() -> Value {
        json!({ "port": 1, "ratio": 0.5, "enabled": false, "ports": [] })
    }
}

#[test]
fn text_parses_into_nested_numbers_and_booleans() {
    let repository = ConfigLoader::testing()
        .with_override(
            "limits",
            json!({ "port": "0080", "ratio": "1.5", "enabled": "YES", "ports": ["80", "443"] }),
        )
        .unwrap()
        .load()
        .unwrap();
    let limits = repository.config::<LimitsConfig>().unwrap();
    assert_eq!((limits.port, limits.ratio, limits.enabled), (80, 1.5, true));
    assert_eq!(limits.ports, [80, 443]);
}

/// 取整、非零即真、`yes` -> 1 与非有限浮点都是有损或无意义的转换，一律 fail-closed。
#[test]
fn lossy_conversions_fail_closed() {
    let cases = [
        ("limits.port", json!(1.5)),
        ("limits.port", json!("yes")),
        ("limits.enabled", json!(0.1)),
        ("limits.enabled", json!(2)),
        ("limits.ratio", json!("nan")),
        ("limits.ports", json!(["80", 1.5])),
    ];
    for (path, value) in cases {
        let repository = ConfigLoader::testing()
            .with_override(path, &value)
            .unwrap()
            .load()
            .unwrap();
        let error = repository.config::<LimitsConfig>().unwrap_err().to_string();
        assert!(
            error.contains("config section limits"),
            "{path}={value}: {error}"
        );
    }
}

/// raw `get` 与 section 读同一个 key 时结论一致：同样拒绝有损转换，同样接受文本形式。
#[test]
fn raw_get_applies_the_same_conversions_as_a_section() {
    let lossy = [
        ("limits.port", json!(1.5)),
        ("limits.port", json!("yes")),
        ("limits.enabled", json!(0.1)),
    ];
    for (path, value) in lossy {
        let repository = ConfigLoader::testing()
            .with_override(path, &value)
            .unwrap()
            .load()
            .unwrap();
        let error = if path.ends_with("port") {
            repository.get::<u16>(path).map(|_| ()).unwrap_err()
        } else {
            repository.get::<bool>(path).map(|_| ()).unwrap_err()
        };
        assert!(!error.to_string().contains(&value.to_string()), "{error}");
    }

    let repository = ConfigLoader::testing()
        .with_override("limits.port", "0010")
        .unwrap()
        .with_override("limits.enabled", "Yes")
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(repository.get::<u16>("limits.port").unwrap(), 10);
    assert_eq!(repository.get::<String>("limits.port").unwrap(), "0010");
    assert!(repository.get::<bool>("limits.enabled").unwrap());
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

    repository.config::<ToggleConfig>().unwrap();
    let unclaimed = repository.unclaimed_namespaces();

    assert!(unclaimed.contains(&"servr".to_string()), "{unclaimed:?}");
    assert!(!unclaimed.contains(&"toggle".to_string()), "{unclaimed:?}");
}

/// 业务直接 `get` 的键有人读取，不算未认领；同一张表里拼错的兄弟键仍要报出。
#[test]
fn a_raw_get_claims_only_the_path_it_read() {
    let repository = ConfigLoader::testing()
        .with_override("myapp.name", "orders")
        .unwrap()
        .with_override("myapp.nmae", "typo")
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(repository.unclaimed_namespaces(), ["myapp"]);

    assert_eq!(repository.get::<String>("myapp.name").unwrap(), "orders");
    assert_eq!(repository.unclaimed_namespaces(), ["myapp.nmae"]);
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
        repository.config::<MailConfig>().unwrap().host,
        "smtp.internal"
    );
    assert_eq!(
        repository.unclaimed_namespaces(),
        ["plugins.cache", "plugins.mial"]
    );
}

#[derive(Debug, Deserialize)]
struct GuardChoice {
    guard: crate::GuardName,
}

impl ConfigSection for GuardChoice {
    const NAMESPACE: &'static str = "choice";
}

#[derive(Debug)]
struct EchoingSection;

impl<'de> Deserialize<'de> for EchoingSection {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let values = std::collections::BTreeMap::<String, String>::deserialize(deserializer)?;
        Err(serde::de::Error::custom(format!("rejected {values:?}")))
    }
}

impl ConfigSection for EchoingSection {
    const NAMESPACE: &'static str = "echoing";
}

#[test]
fn framework_schema_reasons_survive_redaction_while_other_custom_messages_do_not() {
    let accepted = ConfigLoader::testing()
        .with_override("choice.guard", "user")
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(accepted.config::<GuardChoice>().unwrap().guard, "user");

    let reserved = ConfigLoader::testing()
        .with_override("choice.guard", "system")
        .unwrap()
        .load()
        .unwrap()
        .config::<GuardChoice>()
        .unwrap_err()
        .to_string();
    assert!(
        reserved.contains("reserved for framework actors"),
        "{reserved}"
    );
    assert!(reserved.contains("key `choice.guard`"), "{reserved}");

    let echoed = ConfigLoader::testing()
        .with_override("echoing.token", "hunter2")
        .unwrap()
        .load()
        .unwrap()
        .config::<EchoingSection>()
        .unwrap_err()
        .to_string();
    assert!(!echoed.contains("hunter2"), "{echoed}");
}
