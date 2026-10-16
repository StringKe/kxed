//! 示例自己的界面文案。资源名与 service 失败在 render 之外生成，拿不到页面目录，
//! 所以编译进一份 `Builtin` 目录，按 mount 协商出的 locale 取文案。

use kxed::plugins::livecell::sdui::i18n::{Builtin, BuiltinMessage};
use kxed::plugins::livecell::sdui::{Closure, Locale, MessageArg, RenderCtx};
use std::sync::OnceLock;

pub const EN_FTL: &str = include_str!("en.ftl");
pub const ZH_CN_FTL: &str = include_str!("zh-CN.ftl");

/// 目录覆盖的语言要与 `config/livecell.toml` 的 `supported` 一致。
pub const SOURCES: &[(&str, &str)] = &[("en", EN_FTL), ("zh-CN", ZH_CN_FTL)];

fn messages() -> &'static Builtin {
    static MESSAGES: OnceLock<Builtin> = OnceLock::new();
    MESSAGES.get_or_init(|| Builtin::new(SOURCES).expect("fly-tenant catalogs parse"))
}

pub fn message(key: &'static str) -> BuiltinMessage {
    BuiltinMessage::new(messages(), key)
}

pub fn text(locale: &Locale, key: &str) -> String {
    let page = RenderCtx::new("", 0).with_locale(locale, None);
    messages().resolve(&page, key, &[])
}

/// 组件标签：render 时按 page locale 解析。
pub fn label(key: &'static str) -> Closure<String> {
    label_with(key, Vec::new())
}

pub fn label_with(key: &'static str, args: Vec<(&'static str, MessageArg)>) -> Closure<String> {
    Closure::new(move |ctx| ctx.builtin(messages(), key, &args))
}
