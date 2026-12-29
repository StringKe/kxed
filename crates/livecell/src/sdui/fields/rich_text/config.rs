//! 交给浏览器组件的配置 JSON。任何一项变化都会重建编辑器，锁定与 aria 这类随渲染变化的内容不放在这里。

use super::RichText;
use crate::MessageArg;
use crate::sdui::rich_text::{Settings, content_language, editor_assets, merge_options};
use crate::sdui::schema::{ClosureCtx, PreparedField};
use serde_json::{Map, Value, json};

/// 组件界面文案：配置里的键、目录里的 key，以及由浏览器填值的占位符。
const TEXT: &[(&str, &str, Option<&str>)] = &[
    ("richMode", "sdui-richtext-rich-mode", None),
    ("htmlMode", "sdui-richtext-html-mode", None),
    ("tidy", "sdui-richtext-tidy", None),
    ("phoneWidth", "sdui-richtext-phone-width", None),
    ("desktopWidth", "sdui-richtext-desktop-width", None),
    ("images", "sdui-richtext-images", None),
    ("imageAlt", "sdui-richtext-image-alt", None),
    ("line", "sdui-richtext-line", Some("line")),
    ("imageReady", "sdui-richtext-image-ready", None),
    ("imagePending", "sdui-richtext-image-pending", None),
    ("imageUploading", "sdui-richtext-image-uploading", None),
    ("imageImporting", "sdui-richtext-image-importing", None),
    ("imageFailed", "sdui-richtext-image-failed", None),
    ("retry", "sdui-richtext-retry", None),
    ("replace", "sdui-richtext-replace", None),
    ("remove", "sdui-richtext-remove", None),
    ("removeLink", "sdui-richtext-remove-link", None),
    ("uploadFailed", "sdui-richtext-upload-failed", None),
    ("importFailed", "sdui-richtext-import-failed", None),
    ("tooLarge", "sdui-file-too-large", None),
    ("unsupported", "sdui-file-unsupported", None),
    ("badImageKey", "sdui-richtext-bad-image-key", None),
    ("unfinishedImages", "sdui-richtext-unfinished-images", None),
    ("tooLong", "sdui-richtext-too-long", None),
    ("characters", "sdui-richtext-characters", Some("count")),
    ("cloudFailed", "sdui-richtext-cloud-failed", None),
    ("loadFailed", "sdui-richtext-load-failed", None),
    ("sourceKeys", "sdui-richtext-source-keys", None),
];

impl RichText {
    pub(super) fn config(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        settings: &Settings,
    ) -> String {
        let defaults = &settings.defaults;
        let options = match merge_options(&defaults.options, &self.options) {
            Value::Null => Value::Object(Map::new()),
            options => options,
        };
        let language = content_language().unwrap_or_else(|| ctx.locale().clone());
        let direction = match options.get("direction").and_then(Value::as_str) {
            Some(direction @ ("ltr" | "rtl")) => direction.to_string(),
            _ => language.direction().as_str().to_string(),
        };
        let text: Map<String, Value> = TEXT
            .iter()
            .map(|(name, key, placeholder)| {
                // 占位符原样放进文案，由浏览器换成实际的值。
                let message = match placeholder {
                    Some(arg) => {
                        ctx.sdui_with(key, &[(*arg, MessageArg::Text(format!("{{{arg}}}")))])
                    }
                    None => ctx.sdui(key),
                };
                ((*name).to_string(), message.into())
            })
            .collect();
        let mut config = json!({
            "target": prepared.wire_target(&prepared.name),
            "preset": self.preset.unwrap_or(defaults.preset).slug(),
            "options": options,
            "tools": self.tools.as_ref().map(|tools| tools.iter().map(|tool| tool.slug()).collect::<Vec<_>>()),
            "contentCss": self.content_css.get(ctx),
            "lang": language.as_str(),
            "dir": direction,
            "language": jodit_language(ctx.locale().as_str()),
            "maxBytes": self.max_bytes,
            "importImages": self.import_images.get(ctx),
            "edition": defaults.edition.config(settings),
            "assets": editor_assets(settings),
            "text": text,
        });
        if let Some(template) = self.image_template(ctx) {
            config["imageUrl"] = template.into();
            config["accept"] = self.accept.get(ctx).join(",").into();
            if let Some(max_bytes) = &self.image_max_size {
                config["imageMaxBytes"] = max_bytes.get(ctx).into();
            }
        }
        if let Some((label, options)) = &self.link_targets {
            config["linkTargets"] = json!({
                "label": label.get(ctx),
                "attribute": self.link_target_attribute,
                "options": options.get(ctx),
            });
        }
        config.to_string()
    }
}

/// Jodit 的界面语言代码；它没带的语言回落到英文。
fn jodit_language(tag: &str) -> String {
    let tag = tag.to_ascii_lowercase();
    let mut parts = tag.split(['-', '_']);
    let primary = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    match primary {
        "zh" if rest
            .iter()
            .any(|part| matches!(*part, "tw" | "hk" | "mo" | "hant")) =>
        {
            "zh_tw".to_string()
        }
        "zh" => "zh_cn".to_string(),
        "pt" => "pt_br".to_string(),
        "cs" => "cs_cz".to_string(),
        "uk" => "ua".to_string(),
        other => other.to_string(),
    }
}
