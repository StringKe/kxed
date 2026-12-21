use kxed_core::{ConfigError, ConfigSection};
use kxed_i18n::{Locale, LocaleInputs};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
#[cfg(feature = "i18n-db")]
use std::time::Duration;

/// 请求语言协商策略：控制各语言来源的优先级及是否采信浏览器 `Accept-Language` 请求头。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LocaleNegotiation {
    /// 默认（向后兼容）：路径/Query > 显式 Cookie > 用户偏好 > `Accept-Language` > `default_locale`。
    #[default]
    AcceptLanguage,
    /// 用户偏好优先于游客 Cookie：路径/Query > 请求上下文注入的用户 `preferred_locale` > 游客 Cookie > `Accept-Language` > `default_locale`。
    UserPreferenceBeforeCookie,
    /// 默认语言优先：路径/Query > 显式 Cookie > 用户偏好 > `default_locale`，忽略 `Accept-Language`。
    DefaultFirst,
    /// 仅显式覆写：仅认路径/Query 与显式 Cookie，忽略用户偏好与 `Accept-Language`，未命中时严格使用 `default_locale`。
    ExplicitOnly,
}

impl LocaleNegotiation {
    /// 按当前协商策略裁剪并重排请求输入，使下游 `kxed_i18n::negotiate` 按声明优先级匹配。
    pub const fn filter_inputs<'a>(self, inputs: LocaleInputs<'a>) -> LocaleInputs<'a> {
        match self {
            Self::AcceptLanguage => inputs,
            Self::UserPreferenceBeforeCookie => LocaleInputs {
                path: inputs.path,
                cookie: inputs.viewer,
                viewer: inputs.cookie,
                accept_language: inputs.accept_language,
            },
            Self::DefaultFirst => LocaleInputs {
                accept_language: None,
                ..inputs
            },
            Self::ExplicitOnly => LocaleInputs {
                viewer: None,
                accept_language: None,
                ..inputs
            },
        }
    }
}

/// `i18n.sites.<catalog>`：按站点词库域声明的独立 FTL 目录，未命中的 key 自动回退全局词库。
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SiteI18nConfig {
    /// `<dir>/<locale>/*.ftl`；相对路径按进程工作目录解析。
    #[serde(default)]
    pub dir: Option<PathBuf>,
}

/// `i18n.db.*`：数据库动态覆盖翻译的兜底轮询配置。
#[cfg(feature = "i18n-db")]
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct I18nDbConfig {
    /// 跨节点广播丢失时的兜底全量轮询刷新周期，默认 60 秒。
    #[serde(with = "kxed_duration")]
    pub refresh_interval: Duration,
}

#[cfg(feature = "i18n-db")]
impl Default for I18nDbConfig {
    fn default() -> Self {
        Self {
            refresh_interval: Duration::from_secs(60),
        }
    }
}

#[cfg(feature = "i18n-db")]
impl I18nDbConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        ConfigError::ensure_duration_range(
            I18nConfig::NAMESPACE,
            "db.refresh_interval",
            self.refresh_interval,
            Duration::from_millis(10),
            Duration::from_secs(3600),
        )
    }
}

/// `i18n.*`：请求语言的唯一一份协商设置，owner 是 `I18nPlugin` 与 `LivecellPlugin`，`dir` 只归 `I18nPlugin`。
/// 本模块不直接引用 `LivecellPlugin`，它那一份 owner 由 `kxed-plugins::livecell` 为同一类型再登记一次。
#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct I18nConfig {
    /// `<dir>/<locale>/*.ftl`；相对路径按进程工作目录解析。
    pub dir: PathBuf,
    pub default_locale: String,
    /// 可协商的语言，列表或环境变量里的逗号分隔文本（`en,zh-CN`），必须非空并包含默认语言。
    #[serde(deserialize_with = "list_or_text")]
    pub supported: Vec<String>,
    /// 显式覆盖语言偏好 Cookie 名；未配置时自动按 `app.slug` 派生 `<slug>_locale`，无 slug 时使用 `kxed_locale`。
    #[serde(default)]
    pub cookie_name: Option<String>,
    /// 语言协商策略（`accept_language` | `default_first` | `explicit_only`），默认 `accept_language` 保持向后兼容。
    /// 设为 `default_first` 或 `explicit_only` 时忽略 `Accept-Language`，防止英文浏览器把中文后台切回英语。
    #[serde(default)]
    pub negotiation: LocaleNegotiation,
    /// 开发态监听 `.ftl` 文件变更并原子热重载词库（默认 `false`；仅建议在本地开发开启）。
    #[serde(default)]
    pub auto_reload: bool,
    /// 数据库动态覆盖翻译配置（开启 `i18n-db` feature 时生效）。
    #[cfg(feature = "i18n-db")]
    #[serde(default)]
    pub db: I18nDbConfig,
    /// 按站点词库域配置的专属 FTL 目录（`[i18n.sites.<catalog>]`）。
    #[serde(default)]
    pub sites: BTreeMap<String, SiteI18nConfig>,
}

kxed_core::config_section!(
    I18nConfig,
    owners = [crate::i18n::I18nPlugin],
    cluster_consistent = ["dir", "default_locale", "supported"]
);

impl ConfigSection for I18nConfig {
    const NAMESPACE: &'static str = "i18n";

    fn defaults() -> Value {
        #[cfg(feature = "i18n-db")]
        {
            json!({
                "dir": "locales",
                "default_locale": "en",
                "supported": ["en"],
                "cookie_name": null,
                "negotiation": "accept_language",
                "auto_reload": false,
                "db": { "refresh_interval": "60s" },
                "sites": {}
            })
        }
        #[cfg(not(feature = "i18n-db"))]
        {
            json!({
                "dir": "locales",
                "default_locale": "en",
                "supported": ["en"],
                "cookie_name": null,
                "negotiation": "accept_language",
                "auto_reload": false,
                "sites": {}
            })
        }
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.dir.as_os_str().is_empty() {
            return Err(section_error("dir must not be empty"));
        }
        if let Some(name) = &self.cookie_name {
            if name.trim().is_empty() {
                return Err(section_error("cookie_name must not be empty"));
            }
        }
        self.locales().map(drop)?;
        for (name, site) in &self.sites {
            if name.trim().is_empty() {
                return Err(section_error("sites key must not be empty"));
            }
            if let Some(dir) = &site.dir {
                if dir.as_os_str().is_empty() {
                    return Err(section_error(format!("sites.{name}.dir must not be empty")));
                }
            }
        }
        #[cfg(feature = "i18n-db")]
        self.db.validate()?;
        Ok(())
    }
}

impl I18nConfig {
    /// 解析后的默认语言与可协商集合，按规范写法去重；集合必须包含默认语言。
    pub fn locales(&self) -> Result<(Locale, Vec<Locale>), ConfigError> {
        let parse = |field: &str, tag: &str| {
            Locale::parse(tag).map_err(|_| {
                section_error(format!("{field} contains an invalid BCP 47 language tag"))
            })
        };
        let default = parse("default_locale", &self.default_locale)?;
        let mut supported = Vec::new();
        for tag in &self.supported {
            let locale = parse("supported", tag)?;
            if !supported.contains(&locale) {
                supported.push(locale);
            }
        }
        if !supported.contains(&default) {
            return Err(section_error(format!(
                "default_locale {default} must be listed in supported"
            )));
        }
        Ok((default, supported))
    }
}

fn section_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: I18nConfig::NAMESPACE,
        message: message.into(),
    }
}

fn list_or_text<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Supported {
        List(Vec<String>),
        Text(String),
    }
    Ok(match Supported::deserialize(deserializer)? {
        Supported::List(list) => list,
        Supported::Text(text) => text
            .split(',')
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_string)
            .collect(),
    })
}
