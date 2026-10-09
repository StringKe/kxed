use kxed::config::ConfigError;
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
    loader.load()?.section::<MailboxConfig>()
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
