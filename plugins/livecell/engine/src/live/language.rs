//! 事件与只读 query 里的界面语言：runtime 按 page 在 mount 时协商出的 locale 与应用目录注入，事件与 query
//! 里生成的通知、字段错误、提示和页头与 render 走同一种查找顺序。

use super::{EventCtx, QueryCtx};
use crate::i18n::PageLanguage;
use crate::{Catalog, Language, Locale};

impl EventCtx<'_> {
    pub(crate) fn with_language(mut self, language: Language) -> Self {
        self.language = language;
        self
    }

    /// 本 page 的语言；脱离 runtime 构造的事件上下文为 `en`。
    pub fn locale(&self) -> &Locale {
        self.language.locale()
    }

    /// 应用装进 runtime 的目录，与 `MountCtx::catalog`、`RenderCtx::catalog` 同型。
    pub fn catalog(&self) -> Option<&Catalog> {
        self.language.catalog()
    }

    /// 本 page 的 locale 与应用目录，与 `MountCtx::language` 是同一份。
    pub fn language(&self) -> Language {
        self.language.clone()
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

impl QueryCtx<'_> {
    /// 本 page 的语言，与同一 page 的 `EventCtx::locale` 相同。
    pub fn locale(&self) -> &Locale {
        self.language.locale()
    }

    pub fn catalog(&self) -> Option<&Catalog> {
        self.language.catalog()
    }

    pub fn language(&self) -> Language {
        self.language.clone()
    }
}

impl PageLanguage for QueryCtx<'_> {
    fn locale(&self) -> &Locale {
        QueryCtx::locale(self)
    }

    fn catalog(&self) -> Option<&Catalog> {
        QueryCtx::catalog(self)
    }
}
