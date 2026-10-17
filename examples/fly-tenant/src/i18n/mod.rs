//! 示例自己的界面文案只有这一份 `Builtin`：main 经 `LivecellPlugin::with_messages` 交给 runtime，
//! render 之外的资源名、失败文案与组件标签也从它取。

use kxed::plugins::livecell::sdui::i18n::Builtin;
use std::sync::LazyLock;

pub const EN_FTL: &str = include_str!("en.ftl");
pub const ZH_CN_FTL: &str = include_str!("zh-CN.ftl");

/// 目录覆盖的语言要与 `config/livecell.toml` 的 `supported` 一致。
pub static MESSAGES: LazyLock<Builtin> = LazyLock::new(|| {
    Builtin::new(&[("en", EN_FTL), ("zh-CN", ZH_CN_FTL)]).expect("fly-tenant catalogs parse")
});
