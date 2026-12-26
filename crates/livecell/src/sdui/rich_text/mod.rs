//! `RichText` 的应用级设置：预设、Jodit 选项与版本，以及字段与详情页共用的静态文件地址和 `media:` 换地址。

mod edition;
#[cfg(test)]
mod tests;

pub use edition::RichTextEdition;
pub(crate) use edition::editor_assets;

use crate::Locale;
use crate::sdui::{AttrBag, AttrBagExt};
use serde_json::{Map, Value};
use std::cell::RefCell;
use std::sync::Arc;

/// 配置预设。应用级与字段级的 `options` 叠加在预设之上。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum RichTextPreset {
    /// 关掉 Jodit 会改写已有内容的默认行为。
    #[default]
    PreserveHtml,
    /// Jodit 原厂默认。
    JoditDefault,
}

impl RichTextPreset {
    pub(crate) const fn slug(self) -> &'static str {
        match self {
            Self::PreserveHtml => "preserve",
            Self::JoditDefault => "jodit",
        }
    }
}

/// 整个应用的 `RichText` 默认值，经 `LivecellRuntime::set_rich_text_defaults` 登记。
#[derive(Clone, Debug, Default)]
pub struct RichTextDefaults {
    pub preset: RichTextPreset,
    /// Jodit 原生选项，是一个 JSON 对象；`Null` 表示没有。
    pub options: Value,
    pub edition: RichTextEdition,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Settings {
    pub defaults: RichTextDefaults,
    /// 宿主挂载 Livecell 的路径；`None` 用缺省值。
    pub endpoint: Option<String>,
}

impl Settings {
    /// 配置 JSON 里的静态文件地址不经过响应的资产改写，这里换成宿主的挂载路径。
    pub(crate) fn url(&self, asset: String) -> String {
        match (
            &self.endpoint,
            asset.strip_prefix(crate::asset::DEFAULT_ENDPOINT),
        ) {
            (Some(endpoint), Some(rest)) if rest.starts_with("/assets/") => {
                format!("{}{rest}", endpoint.trim_end_matches('/'))
            }
            _ => asset,
        }
    }
}

impl crate::LivecellRuntime {
    /// 启动时登记一次。`options` 不是对象、付费版或云端版配置不完整、主版本与自带的 Jodit 不一致时返回原因，应用应让启动失败。
    pub fn set_rich_text_defaults(&self, defaults: RichTextDefaults) -> Result<(), String> {
        if !matches!(defaults.options, Value::Null | Value::Object(_)) {
            return Err("RichText options must be a JSON object".to_string());
        }
        defaults.edition.validate()?;
        if matches!(defaults.edition, RichTextEdition::Cloud { .. }) {
            tracing::info!(
                target: "kxed::livecell",
                "RichText cloud edition: the page security policy must allow scripts, styles, fonts and requests to https://cloud.xdsoft.net"
            );
        }
        self.update_rich_text(|settings| settings.defaults = defaults);
        Ok(())
    }
}

/// 对象递归合并，数组与标量整个替换。
pub(crate) fn merge_options(base: &Value, over: &Value) -> Value {
    match (base, over) {
        (_, Value::Null) => base.clone(),
        (Value::Object(base), Value::Object(over)) => Value::Object(merge_objects(base, over)),
        _ => over.clone(),
    }
}

fn merge_objects(base: &Map<String, Value>, over: &Map<String, Value>) -> Map<String, Value> {
    let mut merged = base.clone();
    for (key, value) in over {
        let next = match merged.get(key) {
            Some(current @ Value::Object(_)) if value.is_object() => merge_options(current, value),
            _ => value.clone(),
        };
        merged.insert(key.clone(), next);
    }
    merged
}

/// 把正文里的 `media:<key>` 换成按模板给出的地址，其余逐字节不变；模板不含 `{token}` 时原样返回。
pub(crate) fn media_urls(html: &str, template: &str) -> String {
    const MARK: &str = "media:";
    let Some((prefix, suffix)) = template.split_once("{token}") else {
        return html.to_string();
    };
    let mut output = String::with_capacity(html.len());
    let mut copied = 0;
    for (start, _) in html.match_indices(MARK) {
        // `social-media:` 这类更长的词不是占位地址。
        let inside_word = html[..start]
            .bytes()
            .next_back()
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'));
        let rest = &html[start + MARK.len()..];
        let length = rest
            .bytes()
            .take_while(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'/' | b'-')
            })
            .count();
        if inside_word || length == 0 || start < copied {
            continue;
        }
        output.push_str(&html[copied..start]);
        output.push_str(prefix);
        output.push_str(&rest[..length]);
        output.push_str(suffix);
        copied = start + MARK.len() + length;
    }
    output.push_str(&html[copied..]);
    output
}

#[derive(Default)]
struct Scope {
    settings: Option<Arc<Settings>>,
    /// 外层 `LocalizedTabs` 页签的语言，编辑区文档与文本输入框按它设 `lang` 与方向。
    language: Option<Locale>,
}

thread_local! {
    static SCOPE: RefCell<Scope> = RefCell::new(Scope::default());
}

/// 渲染期间的作用域守卫，drop 时还原外层取值（渲染 panic 时同样）。
pub(crate) struct Entered(Option<Scope>);

impl Drop for Entered {
    fn drop(&mut self) {
        if let Some(previous) = self.0.take() {
            SCOPE.with(|scope| *scope.borrow_mut() = previous);
        }
    }
}

fn enter(change: impl FnOnce(&mut Scope)) -> Entered {
    SCOPE.with(|scope| {
        let mut scope = scope.borrow_mut();
        let previous = Scope {
            settings: scope.settings.clone(),
            language: scope.language.clone(),
        };
        change(&mut scope);
        Entered(Some(previous))
    })
}

pub(crate) fn enter_page(settings: Arc<Settings>) -> Entered {
    enter(|scope| scope.settings = Some(settings))
}

pub(crate) fn enter_language(language: Locale) -> Entered {
    enter(|scope| scope.language = Some(language))
}

/// 脱离 runtime 的直接渲染取缺省设置。
pub(crate) fn current() -> Arc<Settings> {
    SCOPE
        .with(|scope| scope.borrow().settings.clone())
        .unwrap_or_default()
}

pub(crate) fn content_language() -> Option<Locale> {
    SCOPE.with(|scope| scope.borrow().language.clone())
}

/// 语言页签里承载正文的控件写上该语言的 `lang` 与 `dir`；标签、提示与布局是给后台人员看的，仍跟随页面。
pub(crate) fn content_attributes(attrs: AttrBag) -> AttrBag {
    match content_language() {
        Some(language) => attrs
            .attr("lang", language.as_str())
            .attr("dir", language.direction().as_str()),
        None => attrs,
    }
}
