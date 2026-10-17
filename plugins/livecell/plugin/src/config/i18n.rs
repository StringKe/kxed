//! `livecell.i18n.*`：默认语言与可协商的语言集合。目录由应用经 `LivecellPlugin::with_catalog` 提供，
//! 集合里的每一项都必须在目录里，`config check` 预检与 build 用同一判定拒绝缺目录的语言。

use super::config_error;
use kxed_core::ConfigError;
use kxed_livecell::Locale;

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct LivecellI18nConfig {
    pub default_locale: String,
    /// 列表，或环境变量里的逗号分隔文本（`en,zh-CN`）。
    #[serde(deserialize_with = "list_or_text")]
    pub supported: Vec<String>,
}

fn list_or_text<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Supported {
        List(Vec<String>),
        Text(String),
    }
    Ok(
        match <Supported as serde::Deserialize>::deserialize(deserializer)? {
            Supported::List(list) => list,
            Supported::Text(text) => text
                .split(',')
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .map(str::to_string)
                .collect(),
        },
    )
}

impl Default for LivecellI18nConfig {
    fn default() -> Self {
        Self {
            default_locale: "en".to_string(),
            supported: vec!["en".to_string()],
        }
    }
}

impl LivecellI18nConfig {
    pub(super) fn defaults() -> serde_json::Value {
        serde_json::json!({ "default_locale": "en", "supported": ["en"] })
    }

    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        self.locales().map(drop)
    }

    /// 解析后的默认语言与集合，按规范写法去重。
    pub fn locales(&self) -> Result<(Locale, Vec<Locale>), ConfigError> {
        let parse = |field: &str, tag: &str| {
            Locale::parse(tag).map_err(|_| {
                config_error(format!(
                    "i18n.{field} contains an invalid BCP 47 language tag"
                ))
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
            return Err(config_error(format!(
                "i18n.default_locale {default} must be listed in i18n.supported"
            )));
        }
        Ok((default, supported))
    }
}
