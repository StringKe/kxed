use kxed_core::{ConfigError, ConfigSection};
use kxed_i18n::Locale;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;

/// `i18n.*`：请求语言的唯一一份协商设置，owner 是 `I18nPlugin` 与 `LivecellPlugin`，`dir` 只归 `I18nPlugin`。
/// 本 crate 不能引用 `LivecellPlugin`，它那一份 owner 由 `kxed-plugin-livecell` 为同一类型再登记一次。
#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct I18nConfig {
    /// `<dir>/<locale>/*.ftl`；相对路径按进程工作目录解析。
    pub dir: PathBuf,
    pub default_locale: String,
    /// 可协商的语言，列表或环境变量里的逗号分隔文本（`en,zh-CN`），必须非空并包含默认语言。
    #[serde(deserialize_with = "list_or_text")]
    pub supported: Vec<String>,
}

kxed_core::config_section!(
    I18nConfig,
    owners = [crate::i18n::I18nPlugin],
    cluster_consistent = ["dir", "default_locale", "supported"]
);

impl ConfigSection for I18nConfig {
    const NAMESPACE: &'static str = "i18n";

    fn defaults() -> Value {
        json!({ "dir": "locales", "default_locale": "en", "supported": ["en"] })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.dir.as_os_str().is_empty() {
            return Err(section_error("dir must not be empty"));
        }
        self.locales().map(drop)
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
