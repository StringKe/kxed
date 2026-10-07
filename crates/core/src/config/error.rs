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
    /// `namespaces` 是全部未认领的 namespace；其中有登记 schema、只是 owner plugin 没注册的另列在
    /// `unregistered_owners`（`<namespace> (<plugin>)`），文案把两类分开给出处理办法。
    #[error("{}", unclaimed_message(.namespaces, .unregistered_owners))]
    UnclaimedNamespaces {
        namespaces: Vec<String>,
        unregistered_owners: Vec<String>,
    },
    #[error("cannot read config file {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("config file {path} is invalid: {message}")]
    ConfigFile { path: PathBuf, message: String },
    #[error("dotenv file {path} is invalid")]
    Dotenv { path: PathBuf },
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
    #[error("config value {path}: {message}")]
    Value { path: String, message: String },
}

impl ConfigError {
    pub(crate) fn section(namespace: &'static str, message: impl Into<String>) -> Self {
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
                    humantime::format_duration(min),
                    humantime::format_duration(max)
                ),
            ))
        }
    }
}

/// 两类都不建议关 strict：那会让这段配置与之后拼错的键一起被静默忽略。
fn unclaimed_message(namespaces: &[String], unregistered_owners: &[String]) -> String {
    let owned = |namespace: &String| {
        unregistered_owners.iter().any(|entry| {
            entry
                .strip_prefix(namespace.as_str())
                .is_some_and(|rest| rest.starts_with(" ("))
        })
    };
    let unknown: Vec<&str> = namespaces
        .iter()
        .filter(|namespace| !owned(namespace))
        .map(String::as_str)
        .collect();
    let mut parts = Vec::new();
    if !unknown.is_empty() {
        parts.push(format!(
            "config namespaces have no schema owner: {}; fix the key, or register the application's own section with kxed::config_section! (or read it before run())",
            unknown.join(", ")
        ));
    }
    if !unregistered_owners.is_empty() {
        parts.push(format!(
            "config sections are read by plugins this App does not register: {}; register the plugin with App::plugin (or App::declare_plugin in a config check branch) or remove the section",
            unregistered_owners.join(", ")
        ));
    }
    parts.join("; ")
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
    if head.starts_with("missing field `") || head.starts_with("unknown field `") {
        return diagnostic(head, expected, Some(key), origin);
    }
    let kind = if head.starts_with("invalid type") {
        "invalid type"
    } else {
        "invalid value"
    };
    diagnostic(kind, expected, Some(key), origin)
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
