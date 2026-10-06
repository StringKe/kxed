//! Fly 后台的内置文案。查找规则与 SDUI 相同：内置目录覆盖的语言直接取，其余语言查应用目录，
//! 最后回到英文。`catalog` 产出预装 SDUI 与 Fly 文案的目录构建器，应用再加自己的 FTL。

#[cfg(test)]
mod tests;

use kxed_livecell_sdui::i18n::{Builtin, CatalogBuilder};
use kxed_livecell_sdui::{Closure, I18nError, Locale, MessageArg, RenderContext, Text};
use std::sync::OnceLock;

pub const EN_FTL: &str = include_str!("en.ftl");
pub const ZH_CN_FTL: &str = include_str!("zh-CN.ftl");

/// Fly 内置目录覆盖的语言与 FTL 源。
pub const SOURCES: &[(&str, &str)] = &[("en", EN_FTL), ("zh-CN", ZH_CN_FTL)];

pub fn builtin() -> &'static Builtin {
    static BUILTIN: OnceLock<Builtin> = OnceLock::new();
    BUILTIN.get_or_init(|| Builtin::new(SOURCES).expect("Fly built-in catalogs parse"))
}

/// 预装 SDUI 与 Fly 文案的目录构建器。
pub fn catalog() -> Result<CatalogBuilder, I18nError> {
    SOURCES.iter().try_fold(
        kxed_livecell_sdui::i18n::catalog()?,
        |builder, (locale, source)| builder.add_ftl(locale, *source),
    )
}

/// 组件属性里的缺省文案：render 时按 page 的 locale 解析。
pub(crate) fn msg(key: &'static str) -> Closure<String> {
    Closure::new(move |ctx| ctx.builtin(builtin(), key, &[]))
}

pub(crate) fn msg_with(
    key: &'static str,
    args: Vec<(&'static str, MessageArg)>,
) -> Closure<String> {
    Closure::new(move |ctx| ctx.builtin(builtin(), key, &args))
}

/// render 期的文案，规则见 `Builtin::resolve`。
pub(crate) fn render_text(
    context: &RenderContext<'_>,
    key: &str,
    args: &[(&str, MessageArg)],
) -> String {
    builtin().resolve(context, key, args)
}

/// mount 记下的 locale 下的文案：通知与页头在 render 之外生成，只认内置目录，
/// 内置目录不覆盖的语言回到英文。
pub(crate) fn text(locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> String {
    render_text(
        &RenderContext::new("", 0).with_locale(locale, None),
        key,
        args,
    )
}

/// 页面上可由应用覆盖的标签：`Text::Plain` 原样输出，`Text::Message` 按 Fly 内置目录与页面目录解析。
pub(crate) fn label(context: &RenderContext<'_>, label: &Text) -> String {
    match label {
        Text::Plain(text) => text.to_string(),
        Text::Message(key) => render_text(context, key, &[]),
    }
}

pub(crate) fn label_closure(label: &Text) -> Closure<String> {
    match label.clone() {
        Text::Plain(text) => Closure::value(text.into_owned()),
        Text::Message(key) => Closure::new(move |ctx| ctx.builtin(builtin(), &key, &[])),
    }
}
