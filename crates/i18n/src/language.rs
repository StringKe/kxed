use crate::{Catalog, I18nError, Locale, TextDirection};
use std::sync::Arc;

/// 取界面文案的唯一参数：协商出的 locale 与应用装进宿主的目录。Livecell 的 `RenderCtx`、`MountCtx`、`EventCtx`、`QueryCtx`、SDUI 的 `ClosureCtx` 与 handler 参数 `RequestLanguage` 都实现它，ctx 之外的值只有 [`Language`]；引用也实现它，ctx 无论是值、`&` 还是 `&mut`，取文案都写 `MESSAGES.text(&ctx, key)`。
pub trait PageLanguage {
    fn locale(&self) -> &Locale;

    fn catalog(&self) -> Option<&Catalog>;

    fn direction(&self) -> TextDirection {
        self.locale().direction()
    }
}

impl<T: PageLanguage + ?Sized> PageLanguage for &T {
    fn locale(&self) -> &Locale {
        (**self).locale()
    }

    fn catalog(&self) -> Option<&Catalog> {
        (**self).catalog()
    }

    fn direction(&self) -> TextDirection {
        (**self).direction()
    }
}

impl<T: PageLanguage + ?Sized> PageLanguage for &mut T {
    fn locale(&self) -> &Locale {
        (**self).locale()
    }

    fn catalog(&self) -> Option<&Catalog> {
        (**self).catalog()
    }

    fn direction(&self) -> TextDirection {
        (**self).direction()
    }
}

/// ctx 之外唯一的 `PageLanguage` 值：组件在 mount 里存 `MountCtx::language()`，Task 与命令取 `LivecellRuntime::language(locale)`，两者都带应用目录。不带应用目录的写 `Language::from(locale)`、`Language::parse(tag)?`，英文写 `Language::default()`。
#[derive(Clone, Debug, Default)]
pub struct Language {
    locale: Locale,
    catalog: Option<Arc<Catalog>>,
}

impl Language {
    pub fn new(locale: Locale, catalog: Option<Arc<Catalog>>) -> Self {
        Self { locale, catalog }
    }

    /// 解析 BCP 47 标签，不带应用目录，规则同 `Locale::parse`。
    pub fn parse(tag: &str) -> Result<Self, I18nError> {
        Locale::parse(tag).map(Self::from)
    }

    pub fn locale(&self) -> &Locale {
        &self.locale
    }

    pub fn direction(&self) -> TextDirection {
        self.locale.direction()
    }

    pub fn catalog(&self) -> Option<&Catalog> {
        self.catalog.as_deref()
    }

    /// 同一份目录的共享句柄，宿主据此把目录交给另一种语言载体而不复制。
    pub fn shared_catalog(&self) -> Option<Arc<Catalog>> {
        self.catalog.clone()
    }
}

impl From<Locale> for Language {
    fn from(locale: Locale) -> Self {
        Self::new(locale, None)
    }
}

impl PageLanguage for Language {
    fn locale(&self) -> &Locale {
        Language::locale(self)
    }

    fn catalog(&self) -> Option<&Catalog> {
        Language::catalog(self)
    }
}
