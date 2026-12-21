use kxed_core::{is_reserved_http_path, ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};

const DEFAULT_ASYNCAPI_PATH: &str = "/asyncapi.json";

#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct OpenApiConfig {
    /// 文档 JSON 的路径。
    pub path: String,
    /// AsyncAPI 文档 JSON 的路径；默认 `"/asyncapi.json"`，设为空字符串 `""` 或 `null` 时关闭挂载。
    #[serde(default = "default_asyncapi_path")]
    pub asyncapi_path: Option<String>,
    /// API 参考页的路径；不设时不挂参考页。
    pub docs_path: Option<String>,
    /// 写进文档 `info.title`，同时作为参考页标题。
    pub title: String,
    /// 写进文档 `info.version`，是接口版本，与应用版本无关。
    pub version: String,
    /// 可选参考页 `<html lang>` 语言标签（默认 `"en"`）。
    #[serde(default)]
    pub lang: Option<String>,
    /// 可选参考页 `<link rel="icon">` 图标地址（未配置时不强制输出空链接）。
    #[serde(default)]
    pub favicon: Option<String>,
    /// 是否将文档与参考页显式登记到 `AnonymousPaths` 允许匿名访问（默认 `false`，受 `auth.default_policy` 保护）。
    #[serde(default)]
    pub public: bool,
}

fn default_asyncapi_path() -> Option<String> {
    Some(DEFAULT_ASYNCAPI_PATH.to_owned())
}

impl OpenApiConfig {
    /// 返回生效的 AsyncAPI 路径；未配置或配置为空串时返回 `None`（关闭挂载）。
    pub fn effective_asyncapi_path(&self) -> Option<&str> {
        self.asyncapi_path
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }
}

kxed_core::config_section!(OpenApiConfig, owners = [crate::openapi::OpenApiPlugin]);

impl ConfigSection for OpenApiConfig {
    const NAMESPACE: &'static str = "openapi";

    fn defaults() -> Value {
        json!({
            "path": "/openapi.json",
            "asyncapi_path": DEFAULT_ASYNCAPI_PATH,
            "title": "API",
            "version": "1.0.0",
            "public": false
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        route_path("path", &self.path)?;
        if let Some(asyncapi) = self.effective_asyncapi_path() {
            route_path("asyncapi_path", asyncapi)?;
            if asyncapi == self.path {
                return Err(invalid("asyncapi_path must differ from path"));
            }
        }
        if let Some(docs) = &self.docs_path {
            route_path("docs_path", docs)?;
            if *docs == self.path {
                return Err(invalid("docs_path must differ from path"));
            }
            if self.effective_asyncapi_path() == Some(docs.as_str()) {
                return Err(invalid("asyncapi_path must differ from docs_path"));
            }
        }
        for (key, value) in [("title", &self.title), ("version", &self.version)] {
            if value.trim().is_empty() {
                return Err(invalid(format!("{key} must not be empty")));
            }
        }
        Ok(())
    }
}

pub(crate) fn validate_route_path(key: &str, path: &str) -> Result<(), ConfigError> {
    route_path(key, path)
}

fn route_path(key: &str, path: &str) -> Result<(), ConfigError> {
    let shaped = path.len() > 1 && path.starts_with('/') && !path.ends_with('/');
    let literal = path
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"/._~-".contains(&byte));
    if !shaped || !literal {
        return Err(invalid(format!(
            "{key} must start with '/', not end with '/' and use only letters, digits and / . _ ~ -, for example \"/openapi.json\""
        )));
    }
    if is_reserved_http_path(path) {
        return Err(invalid(format!("{key} {path} is reserved by kxed")));
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: OpenApiConfig::NAMESPACE,
        message: message.into(),
    }
}
