//! 免费版、付费版与云端版：启动时的完整性与主版本校验，以及交给浏览器的脚本地址。

use super::Settings;
use crate::sdui::render::asset_source_url;
use crate::{AssetSource, Script, Style};
use serde_json::{Value, json};
use std::time::Duration;

const SCRIPT: Script = crate::script!(file: "assets/vendor/jodit.min.js");
const STYLE: Style = crate::style!(file: "assets/vendor/jodit.min.css");

/// HTML 模式切过去时由 Jodit 按顺序加载，「整理格式」用后一组。
const ACE: [Script; 5] = [
    crate::script!(file: "assets/vendor/ace.min.js"),
    crate::script!(file: "assets/vendor/ace-mode-html.min.js"),
    crate::script!(file: "assets/vendor/ace-theme-idle_fingers.min.js"),
    crate::script!(file: "assets/vendor/ace-theme-chrome.min.js"),
    crate::script!(file: "assets/vendor/ace-ext-searchbox.min.js"),
];
const BEAUTIFY: [Script; 3] = [
    crate::script!(file: "assets/vendor/beautify.js"),
    crate::script!(file: "assets/vendor/beautify-css.js"),
    crate::script!(file: "assets/vendor/beautify-html.js"),
];

/// 应用选用的 Jodit 版本。三种用同一套接口与配置，切换不改正文。
#[derive(Clone, Debug, Default)]
pub enum RichTextEdition {
    /// kxed 自带的免费版。
    #[default]
    Free,
    /// 应用自己从 npm 取 `jodit-pro`，用 `script!(file:)` 与 `style!(file:)` 随应用分发。
    Pro {
        script: Script,
        style: Style,
        license: String,
    },
    /// 浏览器从 `cloud.xdsoft.net` 加载。
    Cloud {
        key: String,
        /// 厂商后台设置的版本号，启动时核对主版本，地址固定用这个主版本。
        version: String,
        /// 加载超过这个时长算失败。
        timeout: Duration,
        /// 加载失败时改用免费版。
        fallback: bool,
    },
}

impl RichTextEdition {
    pub(super) fn validate(&self) -> Result<(), String> {
        let expected = major(bundled_version()).unwrap_or_default();
        let matching = |version: &str, edition: &str| {
            if major(version) == Some(expected) {
                Ok(())
            } else {
                Err(format!(
                    "RichText {edition} edition must be Jodit {expected}.x"
                ))
            }
        };
        match self {
            Self::Free => Ok(()),
            Self::Pro {
                script,
                style,
                license,
            } => {
                if license.trim().is_empty() {
                    return Err("RichText pro edition requires a license".to_string());
                }
                let (AssetSource::File { content, .. }, AssetSource::File { content: css, .. }) =
                    (script.source, style.source)
                else {
                    return Err(
                        "RichText pro edition requires script!(file:) and style!(file:)"
                            .to_string(),
                    );
                };
                if content.is_empty() || css.is_empty() {
                    return Err("RichText pro edition files are empty".to_string());
                }
                matching(header_version(content).unwrap_or_default(), "pro")
            }
            Self::Cloud {
                key,
                version,
                timeout,
                ..
            } => {
                if key.trim().is_empty() || version.trim().is_empty() || timeout.is_zero() {
                    return Err(
                        "RichText cloud edition requires a key, a version and a timeout"
                            .to_string(),
                    );
                }
                matching(version, "cloud")
            }
        }
    }

    pub(crate) fn config(&self, settings: &Settings) -> Value {
        let url = |source| settings.url(asset_source_url(source));
        let bundled = || json!({"script": url(SCRIPT.source), "style": url(STYLE.source)});
        match self {
            Self::Free => {
                let mut config = bundled();
                config["kind"] = "free".into();
                config
            }
            Self::Pro {
                script,
                style,
                license,
            } => json!({
                "kind": "pro",
                "script": url(script.source),
                "style": url(style.source),
                "license": license,
            }),
            Self::Cloud {
                key,
                version,
                timeout,
                fallback,
            } => json!({
                "kind": "cloud",
                "script": format!(
                    "https://cloud.xdsoft.net/v{}/jodit-pro/?key={}",
                    major(version).unwrap_or_default(),
                    kxed_utils::codec::encode_url_component(key),
                ),
                "timeoutMs": u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
                "fallback": fallback.then(bundled),
            }),
        }
    }
}

/// HTML 模式的代码框与整理格式要加载的文件。
pub(crate) fn editor_assets(settings: &Settings) -> Value {
    let urls = |scripts: &[Script]| -> Vec<String> {
        scripts
            .iter()
            .map(|script| settings.url(asset_source_url(script.source)))
            .collect()
    };
    json!({"ace": urls(&ACE), "beautify": urls(&BEAUTIFY)})
}

fn bundled_version() -> &'static str {
    header_version(SCRIPT.source.content()).unwrap_or_default()
}

/// Jodit 与 Jodit PRO 的压缩文件开头注释都带 `Version: v4.x.y`。
fn header_version(script: &str) -> Option<&str> {
    let head = script.get(..script.floor_char_boundary(1024))?;
    head.split_once("Version: ")?.1.split_whitespace().next()
}

fn major(version: &str) -> Option<u32> {
    version
        .trim()
        .trim_start_matches('v')
        .split('.')
        .next()?
        .parse()
        .ok()
}
