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

/// `check` 的签名是 `fn(&Self) -> Result<(), String>`。
#[derive(Deserialize, ConfigSection)]
#[config(check = check_mailbox)]
struct MailboxConfig {
    sender: String,
}

fn check_mailbox(_config: &MailboxConfig) -> bool {
    true
}

/// 返回 `AppErr` 同样报出要求的签名。
#[derive(Deserialize, ConfigSection)]
#[config(check = check_relay)]
struct RelayConfig {
    host: String,
}

fn check_relay(_config: &RelayConfig) -> Result<(), AppErr> {
    Ok(())
}

fn main() {}
