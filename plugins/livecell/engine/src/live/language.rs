//! 事件里的界面语言：runtime 按 page 在 mount 时协商出的 locale 与应用目录注入，事件里生成的通知、
//! 字段错误与页头和 render 走同一种查找顺序。

use super::EventCtx;
use crate::i18n::PageLanguage;
use crate::{Catalog, Locale};
use std::sync::Arc;

impl EventCtx<'_> {
    pub(crate) fn with_locale(mut self, locale: Locale, catalog: Option<Arc<Catalog>>) -> Self {
        self.locale = locale;
        self.catalog = catalog;
        self
    }

    /// 本 page 的语言；脱离 runtime 构造的事件上下文为 `en`。
    pub fn locale(&self) -> &Locale {
        &self.locale
    }

    /// 应用装进 runtime 的目录，与 `MountCtx::catalog`、`RenderCtx::catalog` 同型。
    pub fn catalog(&self) -> Option<&Catalog> {
        self.catalog.as_deref()
    }
}

impl PageLanguage for EventCtx<'_> {
    fn locale(&self) -> &Locale {
        EventCtx::locale(self)
    }

    fn catalog(&self) -> Option<&Catalog> {
        EventCtx::catalog(self)
    }
}
