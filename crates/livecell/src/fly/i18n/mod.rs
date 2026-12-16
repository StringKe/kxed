//! Fly 后台的内置文案。查找规则与 SDUI 相同：应用目录里 page locale 的同名 key 优先，其次是内置目录，最后回到英文。
//! `catalog_builder` 产出预装 SDUI 与 Fly 文案的目录构建器，`LivecellPlugin::with_messages` 用它装入应用文案。

#[cfg(test)]
mod tests;

use crate::sdui::i18n::{Builtin, CatalogBuilder};
use crate::sdui::{Closure, I18nError, MessageArg, PageLanguage, Text};
use std::sync::OnceLock;

pub const EN_FTL: &str = include_str!("en.ftl");
pub const HI_FTL: &str = include_str!("hi.ftl");
pub const ZH_CN_FTL: &str = include_str!("zh-CN.ftl");

/// Fly 内置目录覆盖的语言与 FTL 源。
pub const SOURCES: &[(&str, &str)] = &[("en", EN_FTL), ("hi", HI_FTL), ("zh-CN", ZH_CN_FTL)];

pub fn builtin() -> &'static Builtin {
    static BUILTIN: OnceLock<Builtin> = OnceLock::new();
    BUILTIN.get_or_init(|| Builtin::new(SOURCES).expect("Fly built-in catalogs parse"))
}

/// 预装 SDUI 与 Fly 文案的目录构建器。
pub fn catalog_builder() -> Result<CatalogBuilder, I18nError> {
    crate::sdui::i18n::catalog_builder()?.add_sources(SOURCES)
}

/// 组件属性里的缺省文案：render 时按 page 的 locale 解析。
pub(crate) fn msg(key: &'static str) -> Closure<String> {
    Closure::new(move |ctx| builtin().text(ctx, key))
}

pub(crate) fn msg_with(
    key: &'static str,
    args: Vec<(&'static str, MessageArg)>,
) -> Closure<String> {
    Closure::new(move |ctx| text(ctx, key, &args))
}

/// render、mount 与事件里的文案都按 `page` 取，规则见 `Builtin::text`。
pub(crate) fn text(page: &impl PageLanguage, key: &str, args: &[(&str, MessageArg)]) -> String {
    let gaps = gap_args(args);
    let mut all: Vec<(&str, MessageArg)> = args.to_vec();
    all.extend(gaps.iter().map(|(name, gap)| (name.as_str(), gap.clone())));
    builtin().text_with(page, key, &all)
}

/// 每个文本参数附带 `<名>_gap`：值以拉丁字母或数字开头时是一个空格，否则为空。
/// 中文模板写 `新建{ $resource_gap }{ $resource }`，汉字与英文名之间才留空格，中文名照旧紧贴。
fn gap_args(args: &[(&str, MessageArg)]) -> Vec<(String, MessageArg)> {
    args.iter()
        .filter_map(|(name, arg)| match arg {
            MessageArg::Text(text) => Some((name, text)),
            MessageArg::Number(_) => None,
        })
        .map(|(name, text)| {
            let latin = text
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric());
            let gap = if latin { " " } else { "" };
            (format!("{name}_gap"), MessageArg::from(gap))
        })
        .collect()
}

/// 页面上可由应用覆盖的标签：`Text::Plain` 原样输出，`Text::Message` 按 Fly 内置目录与页面目录解析。
pub(crate) fn label(page: &impl PageLanguage, label: &Text) -> String {
    match label {
        Text::Plain(text) => text.to_string(),
        Text::Message(key) => builtin().text(page, key),
    }
}

pub(crate) fn label_closure(label: &Text) -> Closure<String> {
    match label.clone() {
        Text::Plain(text) => Closure::value(text.into_owned()),
        Text::Message(key) => Closure::new(move |ctx| builtin().text(ctx, &key)),
    }
}
