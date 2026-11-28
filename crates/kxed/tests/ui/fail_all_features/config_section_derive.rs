use kxed::prelude::*;

/// 缺省值按字段类型做编译期检查。
#[derive(Deserialize, ConfigSection)]
struct LimitsConfig {
    #[config(default = "many")]
    max_rows: usize,
}

/// section 要能从配置反序列化，漏掉 `Deserialize` 时报 trait 约束。
#[derive(ConfigSection)]
struct PlainConfig {
    #[config(default = 1)]
    retries: u32,
}

#[derive(Deserialize, ConfigSection)]
struct UnknownFieldArgumentConfig {
    #[config(required)]
    sender: String,
}

#[derive(Deserialize, ConfigSection)]
#[config(prefix = "mail")]
struct UnknownStructArgumentConfig {
    sender: String,
}

struct DummyPlugin;

#[derive(Deserialize, ConfigSection)]
#[config(owner = DummyPlugin)]
struct SingularOwnerConfig {
    sender: String,
}

#[derive(Deserialize, ConfigSection)]
#[config(owners = DummyPlugin)]
struct UnbracketedOwnersConfig {
    sender: String,
}

#[derive(Deserialize, ConfigSection)]
#[config(namespace = "Mail-Box")]
struct InvalidNamespaceConfig {
    sender: String,
}

#[derive(Deserialize, ConfigSection)]
#[serde(rename_all = "camelCase")]
struct RenamedConfig {
    max_rows: usize,
}

#[derive(Deserialize, ConfigSection)]
struct TupleConfig(usize);

/// `check` 的签名是 `fn(&Self) -> Result<(), E>`，`E` 实现 `Display`。
#[derive(Deserialize, ConfigSection)]
#[config(check = check_mailbox)]
struct MailboxConfig {
    sender: String,
}

fn check_mailbox(_config: &MailboxConfig) -> bool {
    true
}

/// 错误类型不实现 `Display` 时报错指向 `check`，并列出要求 `E: Display` 的实现。
#[derive(Deserialize, ConfigSection)]
#[config(check = check_relay)]
struct RelayConfig {
    host: String,
}

fn check_relay(_config: &RelayConfig) -> Result<(), ()> {
    Ok(())
}

fn main() {}
