//! 上下文的语言与文案：按 page 的 locale 与目录解析。

use super::ClosureCtx;
use crate::sdui::{Catalog, Locale, MessageArg, PageLanguage, RenderCtx, Text};
use std::sync::OnceLock;

impl<'a> ClosureCtx<'a> {
    /// 带上 render 的语言与目录：本上下文求值的文案按该 page 的 locale 解析。
    pub fn with_page_language(self, ctx: RenderCtx<'a>) -> Self {
        self.with_language(ctx.locale(), ctx.catalog())
    }
    pub(crate) const fn with_language(
        mut self,
        locale: &'a Locale,
        catalog: Option<&'a Catalog>,
    ) -> Self {
        self.locale = Some(locale);
        self.catalog = catalog;
        self
    }

    /// 本 page 的语言；脱离 runtime 的直接渲染为 `en`。
    pub fn locale(&self) -> &'a Locale {
        static EN: OnceLock<Locale> = OnceLock::new();
        self.locale.unwrap_or_else(|| EN.get_or_init(Locale::en))
    }

    /// 应用目录里的文案，规则同 `RenderCtx::t`。
    pub fn t(&self, key: &str) -> String {
        self.t_with(key, &[])
    }
    pub fn t_with(&self, key: &str, args: &[(&str, MessageArg)]) -> String {
        crate::sdui::i18n::app_text(self, key, args)
    }

    /// `Text::msg` 先认 SDUI 内置 key，其余交给应用目录。
    pub fn text(&self, text: &Text) -> String {
        match text {
            Text::Plain(text) => text.to_string(),
            Text::Message(key) => self.sdui(key),
        }
    }
    pub(crate) fn sdui(&self, key: &str) -> String {
        self.sdui_with(key, &[])
    }
    pub(crate) fn sdui_with(&self, key: &str, args: &[(&str, MessageArg)]) -> String {
        crate::sdui::i18n::builtin().text_with(self, key, args)
    }
}

impl PageLanguage for ClosureCtx<'_> {
    fn locale(&self) -> &Locale {
        ClosureCtx::locale(self)
    }

    fn catalog(&self) -> Option<&Catalog> {
        self.catalog
    }
}
