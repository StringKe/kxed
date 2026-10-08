//! 界面文案的语言目录与协商。目录用 Fluent（FTL）书写，locale 在 mount 时协商一次并随 page
//! 保存，render 经 `RenderContext::t` 同步取文案；宿主负责从请求里取协商输入。

mod catalog;
mod negotiate;
#[cfg(test)]
mod tests;

pub(crate) use catalog::fallback;
pub use catalog::{Catalog, CatalogBuilder, MessageArg};
pub use negotiate::{negotiate, LocaleInputs, LOCALE_COOKIE};

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;
use unic_langid::LanguageIdentifier;

/// 语言标签的长度上限：cookie 与 Viewer 偏好都是不可信输入，先截断判定再交给解析器。
pub const MAX_LOCALE_BYTES: usize = 64;

#[non_exhaustive]
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum I18nError {
    #[error("`{0}` is not a valid BCP 47 language tag")]
    InvalidLocale(String),
    #[error("the Fluent catalog for {locale} has syntax errors: {errors}")]
    Syntax { locale: String, errors: String },
    #[error("the Fluent catalog for {locale} defines a message twice: {errors}")]
    Duplicate { locale: String, errors: String },
    #[error("supported locale {0} has no catalog")]
    MissingCatalog(String),
    #[error("default locale {0} is not in the supported locales")]
    DefaultUnsupported(String),
    #[error("the Livecell i18n setup is already installed")]
    AlreadyInstalled,
}

/// 规范化后的 BCP 47 标签（如 `zh-CN`），比较与做 cookie 值都用规范写法。
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Locale(Arc<str>);

impl Locale {
    pub fn parse(tag: &str) -> Result<Self, I18nError> {
        let tag = tag.trim();
        if tag.is_empty() || tag.len() > MAX_LOCALE_BYTES {
            return Err(I18nError::InvalidLocale(truncated(tag)));
        }
        let invalid = || I18nError::InvalidLocale(truncated(tag));
        let canonical = tag
            .parse::<LanguageIdentifier>()
            .map_err(|_| invalid())?
            .to_string();
        // 少数畸形标签的规范写法再解析会换一种写法：这样的值做 cookie 与比较键都不稳定，按非法处理。
        match canonical.parse::<LanguageIdentifier>() {
            Ok(again) if again.to_string() == canonical => Ok(Self(Arc::from(canonical))),
            _ => Err(invalid()),
        }
    }

    pub fn en() -> Self {
        Self(Arc::from("en"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn from_id(id: &LanguageIdentifier) -> Self {
        Self(Arc::from(id.to_string()))
    }

    pub(crate) fn id(&self) -> LanguageIdentifier {
        self.0
            .parse()
            .expect("a Locale holds a canonical language tag")
    }
}

fn truncated(tag: &str) -> String {
    tag.chars().take(MAX_LOCALE_BYTES).collect()
}

impl Default for Locale {
    fn default() -> Self {
        Self::en()
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl fmt::Debug for Locale {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Locale({})", self.0)
    }
}

/// 组件声明期就要给出、渲染期才知道语言的文案：`Text::msg` 存目录 key，
/// 由 render 时的 locale 解析；普通字符串原样输出。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Text {
    Plain(Cow<'static, str>),
    Message(Cow<'static, str>),
}

impl Text {
    pub fn plain(text: impl Into<Cow<'static, str>>) -> Self {
        Self::Plain(text.into())
    }

    pub fn msg(key: impl Into<Cow<'static, str>>) -> Self {
        Self::Message(key.into())
    }

    pub fn resolve(&self, context: &crate::RenderContext<'_>) -> Cow<'_, str> {
        match self {
            Self::Plain(text) => Cow::Borrowed(text),
            Self::Message(key) => Cow::Owned(context.t(key)),
        }
    }

    pub fn resolve_in(&self, catalog: Option<&Catalog>, locale: &Locale) -> Cow<'_, str> {
        match (self, catalog) {
            (Self::Plain(text), _) => Cow::Borrowed(text),
            (Self::Message(key), Some(catalog)) => Cow::Owned(catalog.message(locale, key)),
            (Self::Message(key), None) => Cow::Borrowed(key),
        }
    }
}

impl From<&'static str> for Text {
    fn from(text: &'static str) -> Self {
        Self::plain(text)
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        Self::plain(text)
    }
}

/// [`LivecellRuntime::i18n`](crate::LivecellRuntime::i18n) 的同一判定，不消耗目录：宿主的预检与 build 都调它，两处结论一致。
pub fn check_setup(
    catalog: &Catalog,
    default: &Locale,
    supported: &[Locale],
) -> Result<(), I18nError> {
    if !supported.contains(default) {
        return Err(I18nError::DefaultUnsupported(default.to_string()));
    }
    // 没有目录时只能有一种语言：协商出别的 locale 也没有任何文案可换。
    let bare = catalog.is_empty() && supported.len() == 1;
    match supported
        .iter()
        .find(|locale| !bare && !catalog.contains(locale))
    {
        Some(missing) => Err(I18nError::MissingCatalog(missing.to_string())),
        None => Ok(()),
    }
}

/// runtime 持有的语言设置：目录、默认 locale 与可协商的集合。
pub(crate) struct I18nSetup {
    pub(crate) catalog: Catalog,
    pub(crate) default: Locale,
    pub(crate) supported: Vec<Locale>,
}

impl I18nSetup {
    pub(crate) fn new(
        catalog: Catalog,
        default: Locale,
        supported: Vec<Locale>,
    ) -> Result<Self, I18nError> {
        check_setup(&catalog, &default, &supported)?;
        Ok(Self {
            catalog,
            default,
            supported,
        })
    }

    /// 对端节点或旧 cookie 带来的 locale 不在本机集合里时回到默认值。
    pub(crate) fn admit(&self, locale: Locale) -> Locale {
        if self.supported.contains(&locale) {
            locale
        } else {
            self.default.clone()
        }
    }
}
