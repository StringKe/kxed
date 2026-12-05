use std::path::{Path, PathBuf};
use thiserror::Error;

#[non_exhaustive]
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("config repository is unavailable")]
    Unavailable,
    #[error("config path {0:?} is invalid")]
    InvalidPath(String),
    #[error("config environment {0:?} is invalid")]
    InvalidEnvironment(String),
    #[error("selected config directory {path} is not a directory")]
    MissingConfigDir { path: PathBuf },
    #[error("config environment {environment:?} selected but {path} does not exist")]
    MissingEnvironment { environment: String, path: PathBuf },
    #[error("{name} in {path} cannot select the configuration environment")]
    EnvironmentSelector { path: PathBuf, name: &'static str },
    /// 编入 binary 的 `ConfigSection` 都认领自己的 namespace，剩下的多半是拼错的键。
    #[error(
        "config namespaces have no ConfigSection: {}; fix the key, or declare the section with #[derive(ConfigSection)]",
        .namespaces.join(", ")
    )]
    UnclaimedNamespaces { namespaces: Vec<String> },
    /// 这段配置只有对应 plugin 读取，plugin 漏注册时它既不生效也不被校验，多半是漏写了注册。
    #[error(
        "config sections are read by plugins this App does not register: {}; register the plugin with App::plugin or App::plugins_with, remove the section, or declare App::uses_config::<Section>() if the App uses it directly",
        .sections.join(", ")
    )]
    UnregisteredOwners { sections: Vec<String> },
    #[error("cannot read config file {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("config file {path} is invalid: {message}")]
    ConfigFile { path: PathBuf, message: String },
    #[error("dotenv file {path} is invalid")]
    Dotenv { path: PathBuf },
    /// 加密配置文件读不出来：密钥缺失或格式不对、密文被改或密钥不对、明文不是 TOML；不带明文与密钥。
    #[error("credentials file {path}: {message}")]
    Credentials { path: PathBuf, message: String },
    /// 经 `KXED__*_FILE` 或 `CREDENTIALS_DIRECTORY` 读入的机密文件非法或超限；不带明文内容。
    #[error("secret file for {variable}{}: {message}", path.as_ref().map(|p| format!(" ({})", p.display())).unwrap_or_default())]
    SecretFile {
        variable: String,
        path: Option<PathBuf>,
        message: String,
    },
    /// 同名直接环境变量与 `*_FILE` 变量同时非空，拒绝静默覆盖。
    #[error("both {variable} and {file_variable} are set; keep only one")]
    EnvFileConflict {
        variable: String,
        file_variable: String,
    },
    #[error("configuration sources are invalid: {message}")]
    Sources { message: String },
    #[error("environment variable {0} must contain valid UTF-8")]
    NonUnicodeEnvironment(String),
    #[error("legacy environment variable {name} is unsupported; use {replacement}")]
    LegacyEnvironment {
        name: &'static str,
        replacement: &'static str,
    },
    #[error("config section {namespace}: {message}")]
    Section {
        namespace: &'static str,
        message: String,
    },
    #[error(
        "config namespace {namespace} is owned by {owner}; {requested} cannot read it as another schema"
    )]
    NamespaceOwner {
        namespace: &'static str,
        owner: &'static str,
        requested: &'static str,
    },
    #[error(
        "config namespace {namespace} is declared by both {first} and {second}; give one of them another namespace with #[config(namespace = \"..\")]"
    )]
    NamespaceConflict {
        namespace: &'static str,
        first: &'static str,
        second: &'static str,
    },
    #[error("config value {path}: {message}")]
    Value { path: String, message: String },
}

impl ConfigError {
    /// `ConfigSection` 校验失败；`#[config(check = ..)]` 返回的文案经这里带上 namespace。
    pub fn section(namespace: &'static str, message: impl Into<String>) -> Self {
        Self::Section {
            namespace,
            message: message.into(),
        }
    }

    pub fn ensure_range(
        namespace: &'static str,
        name: &str,
        value: u64,
        min: u64,
        max: u64,
    ) -> Result<(), Self> {
        if (min..=max).contains(&value) {
            Ok(())
        } else {
            Err(Self::section(
                namespace,
                format!("{name} must be between {min} and {max}"),
            ))
        }
    }

    pub fn ensure_duration_range(
        namespace: &'static str,
        name: &str,
        value: std::time::Duration,
        min: std::time::Duration,
        max: std::time::Duration,
    ) -> Result<(), Self> {
        if (min..=max).contains(&value) {
            Ok(())
        } else {
            Err(Self::section(
                namespace,
                format!(
                    "{name} must be between {} and {}",
                    kxed_duration::format_duration(min),
                    kxed_duration::format_duration(max)
                ),
            ))
        }
    }
}

pub(crate) fn sanitized(error: &config::ConfigError) -> String {
    use config::ConfigError as Error;
    match error {
        Error::Frozen => "configuration is frozen".into(),
        Error::NotFound(key) => format!("missing key `{key}`"),
        Error::PathParse { cause } => format!("invalid key path: {cause}"),
        Error::FileParse { uri, .. } => match uri {
            Some(uri) => format!("cannot parse `{uri}`"),
            None => "cannot parse configuration file".into(),
        },
        Error::Type {
            origin,
            expected,
            key,
            ..
        } => diagnostic("invalid type", expected, key.as_deref(), origin.as_deref()),
        Error::At { error, origin, key } => diagnostic(
            &sanitized(error),
            "valid configuration",
            key.as_deref(),
            origin.as_deref(),
        ),
        Error::Message(_) => "configuration provider rejected its input".into(),
        Error::Foreign(_) => "configuration provider failed".into(),
        _ => "configuration provider failed".into(),
    }
}

/// toml 的原文诊断会回显出错行，其中可能有 secret；只附加由 span 换算出的行列。
pub(crate) fn file_diagnostic(path: &Path, error: &config::ConfigError) -> String {
    let message = sanitized(error);
    match parse_position(path, error) {
        Some((line, column)) => format!("{message} at line {line}, column {column}"),
        None => message,
    }
}

fn parse_position(path: &Path, error: &config::ConfigError) -> Option<(usize, usize)> {
    let config::ConfigError::FileParse { cause, .. } = error else {
        return None;
    };
    let start = cause.downcast_ref::<toml::de::Error>()?.span()?.start;
    let text = std::fs::read_to_string(path).ok()?;
    let before = text.get(..start)?;
    let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
    Some((
        before.matches('\n').count() + 1,
        before[line_start..].chars().count() + 1,
    ))
}

const SCHEMA_REASON: &str = "kxed schema: ";

/// 标记不回显输入值的拒绝原因，配置诊断据此原样保留；未标记的 custom 消息可能带输入值，一律脱敏。
pub fn config_schema_error<E: serde::de::Error>(reason: impl std::fmt::Display) -> E {
    E::custom(format_args!("{SCHEMA_REASON}{reason}"))
}

/// serde 的类型错误原文带着输入值，只保留 `expected` 之后由 schema 给出的部分；缺字段与未知字段只含字段名。
pub(crate) fn field_diagnostic(message: &str, key: &str, origin: Option<&str>) -> String {
    if let Some(reason) = message.strip_prefix(SCHEMA_REASON) {
        return located(format!("invalid value: {reason}"), Some(key), origin);
    }
    let (head, expected) = message
        .rsplit_once(", expected ")
        .unwrap_or((message, "valid configuration"));
    if let Some(field) = head
        .strip_prefix("missing field `")
        .and_then(|rest| rest.strip_suffix('`'))
    {
        return required(&format!("{key}.{field}"));
    }
    if head.starts_with("unknown field `") {
        return diagnostic(head, expected, Some(key), origin);
    }
    let kind = if head.starts_with("invalid type") {
        "invalid type"
    } else {
        "invalid value"
    };
    diagnostic(kind, expected, Some(key), origin)
}

/// 必填项缺失时直接给出两种写法：配置文件按第一段 namespace 命名，环境变量按 `KXED__` 加 `__` 分隔。
fn required(key: &str) -> String {
    let file = key.split('.').next().unwrap_or(key);
    let variable = key.replace('.', "__").to_ascii_uppercase();
    format!("`{key}` is required: set it in config/{file}.toml or KXED__{variable}")
}

fn diagnostic(kind: &str, expected: &str, key: Option<&str>, origin: Option<&str>) -> String {
    located(format!("{kind}; expected {expected}"), key, origin)
}

fn located(mut message: String, key: Option<&str>, origin: Option<&str>) -> String {
    if let Some(key) = key {
        message.push_str(&format!(" for key `{key}`"));
    }
    if let Some(origin) = origin {
        message.push_str(&format!(" in `{origin}`"));
    }
    message
}
