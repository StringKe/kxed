use kxed::config::{ConfigError, SecretString};
use kxed::prelude::*;

#[derive(Deserialize, ConfigSection)]
#[config(check = check_mailbox)]
struct MailboxConfig {
    sender: String,
    #[config(default = 256)]
    max_text_bytes: usize,
    #[config(default = "inbox")]
    folder: String,
}

fn check_mailbox(config: &MailboxConfig) -> Result<(), String> {
    (1..=4096)
        .contains(&config.max_text_bytes)
        .then_some(())
        .ok_or_else(|| "max_text_bytes must be in 1..=4096".to_owned())
}

fn load(
    overrides: &[(&str, kxed::serde_json::Value)],
) -> Result<std::sync::Arc<MailboxConfig>, ConfigError> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone())?;
    }
    loader.load()?.config::<MailboxConfig>()
}

/// namespace 取类型名去掉 `Config` 的 snake_case；写了 `default` 的字段可省略，字符串缺省值转成字段类型。
#[test]
fn defaults_fill_omitted_fields() {
    assert_eq!(
        <MailboxConfig as kxed::config::ConfigSection>::NAMESPACE,
        "mailbox"
    );
    let config = load(&[("mailbox.sender", "ops@example.com".into())]).unwrap();
    assert_eq!(
        (
            config.sender.as_str(),
            config.max_text_bytes,
            config.folder.as_str()
        ),
        ("ops@example.com", 256, "inbox")
    );
}

/// 没写 `default` 的字段必填，报错直接给出配置文件与环境变量两种写法。
#[test]
fn a_missing_required_field_names_both_fixes() {
    let error = load(&[]).err().expect("sender is required").to_string();
    assert!(
        error.contains(
            "`mailbox.sender` is required: set it in config/mailbox.toml or KXED__MAILBOX__SENDER"
        ),
        "{error}"
    );
}

/// `check` 的拒绝原因带上 namespace 交给调用方。
#[test]
fn the_check_function_rejects_with_the_namespace() {
    let error = load(&[
        ("mailbox.sender", "ops@example.com".into()),
        ("mailbox.max_text_bytes", 0.into()),
    ])
    .err()
    .expect("0 is out of range")
    .to_string();
    assert!(error.contains("mailbox"), "{error}");
    assert!(
        error.contains("max_text_bytes must be in 1..=4096"),
        "{error}"
    );
}

#[derive(Deserialize)]
struct UiProvider {
    #[allow(dead_code)]
    api_key: String,
}

#[derive(Deserialize, ConfigSection)]
#[config(secret_keys = ["provider.api_key"])]
struct UiVaultConfig {
    token: SecretString,
    #[serde(
        rename = "backup-token",
        alias = "backup_token",
        alias = "legacy-backup"
    )]
    backup: Option<SecretString>,
    #[config(secret)]
    dsn: String,
    #[config(default = "eu")]
    region: String,
    #[allow(dead_code)]
    provider: Option<UiProvider>,
}

/// `Secret`/`SecretString` 字段（含 `Option`）与 `#[config(secret)]` 字段按配置里的键名登记，`#[serde(alias)]` 的每个别名一并登记，
/// 嵌套结构体里的键由 `secret_keys` 写出路径。
#[test]
fn config_section_registers_secret_keys() {
    let check = kxed_core::section_checks()
        .into_iter()
        .find(|check| check.namespace == <UiVaultConfig as kxed::config::ConfigSection>::NAMESPACE)
        .expect("the derive registers the section");
    assert_eq!(
        check.secret_keys,
        [
            "token",
            "backup-token",
            "backup_token",
            "legacy-backup",
            "dsn",
            "provider.api_key"
        ]
    );
}
