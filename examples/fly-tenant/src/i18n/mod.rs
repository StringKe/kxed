//! 示例自己的界面文案。资源名与 service 失败在 render 之外生成，所以编译进一份 `Builtin` 目录；
//! 同一组 FTL 经 `add_sources` 交给 runtime 后，组件里的 `ctx.t` 也能取到。

use kxed::plugins::livecell::sdui::i18n::{Builtin, BuiltinMessage};
use kxed::plugins::livecell::sdui::{Closure, Locale, MessageArg};
use std::sync::LazyLock;

pub const EN_FTL: &str = include_str!("en.ftl");
pub const ZH_CN_FTL: &str = include_str!("zh-CN.ftl");

/// 目录覆盖的语言要与 `config/livecell.toml` 的 `supported` 一致。
pub const SOURCES: &[(&str, &str)] = &[("en", EN_FTL), ("zh-CN", ZH_CN_FTL)];

pub static MESSAGES: LazyLock<Builtin> =
    LazyLock::new(|| Builtin::new(SOURCES).expect("fly-tenant catalogs parse"));

pub fn message(key: &'static str) -> BuiltinMessage {
    MESSAGES.message(key)
}

pub fn text(locale: &Locale, key: &str) -> String {
    MESSAGES.text(locale, key)
}

pub fn label(key: &'static str) -> Closure<String> {
    MESSAGES.label(key)
}

pub fn label_with(key: &'static str, args: Vec<(&'static str, MessageArg)>) -> Closure<String> {
    MESSAGES.label_with(key, args)
}
