use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("config repository is unavailable")]
    Unavailable,
    #[error("config path {0:?} is invalid")]
    InvalidPath(String),
    #[error("config environment {0:?} is invalid")]
    InvalidEnvironment(String),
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

fn diagnostic(kind: &str, expected: &str, key: Option<&str>, origin: Option<&str>) -> String {
    let mut message = format!("{kind}; expected {expected}");
    if let Some(key) = key {
        message.push_str(&format!(" for key `{key}`"));
    }
    if let Some(origin) = origin {
        message.push_str(&format!(" in `{origin}`"));
    }
    message
}
