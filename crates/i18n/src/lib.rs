//! Fluent 文案目录与 BCP 47 语言协商，不依赖 kxed runtime。普通 HTTP 的 `kxed-plugins::i18n` 与 Livecell 共用这一份实现。
//!
//! ```
//! use kxed_i18n::{Catalog, I18n, Locale, LocaleInputs, MessageArg};
//!
//! let catalog = Catalog::builder()
//!     .add_ftl("en", "greeting = Hello, { $name }!")?
//!     .add_ftl("zh-CN", "greeting = 你好，{ $name }！")?
//!     .build();
//! let i18n = I18n::new(catalog, Locale::en(), vec![Locale::en(), Locale::parse("zh-CN")?])?;
//! let locale = i18n.negotiate(LocaleInputs {
//!     accept_language: Some("zh-CN,zh;q=0.9,en;q=0.5"),
//!     ..LocaleInputs::default()
//! });
//! assert_eq!(locale.as_str(), "zh-CN");
//! assert_eq!(i18n.t_with(&locale, "greeting", &[("name", MessageArg::from("Ada"))]), "你好，Ada！");
//! # Ok::<(), kxed_i18n::I18nError>(())
//! ```

mod catalog;
mod cookie;
mod dir;
mod format;
mod language;
mod locale;
mod negotiate;
#[cfg(test)]
mod tests;

pub use catalog::{Catalog, CatalogBuilder, MessageArg};
pub use cookie::{cookie_locale, locale_set_cookie, LOCALE_COOKIE, LOCALE_COOKIE_MAX_AGE};
pub use dir::load_dir;
pub use format::DateLength;
pub use language::{Language, PageLanguage};
pub use locale::{Locale, MAX_LOCALE_BYTES};
pub use negotiate::{negotiate, LocaleInputs, MAX_ACCEPT_LANGUAGE_BYTES};

use std::sync::Arc;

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
    #[error("cannot read {path}: {message}")]
    Io { path: String, message: String },
    #[error("the i18n setup is already installed")]
    AlreadyInstalled,
    #[error("`{0}` is not an ISO 4217 currency code")]
    InvalidCurrency(String),
    #[error("`{0}` is not an RFC 3339 or ISO 8601 date or date-time")]
    InvalidDateTime(String),
}

/// [`I18n::new`] 的同一判定，不消耗目录：宿主的预检与启动都调它，两处结论一致。
/// 默认语言必须在可协商集合里；目录非空时集合里每种语言都要有目录。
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

/// 目录、默认语言与可协商集合的组合。构造时按 [`check_setup`] 校验，并把目录的回退语言绑定为默认语言。
#[derive(Debug)]
pub struct I18n {
    catalog: Arc<Catalog>,
    default: Locale,
    supported: Vec<Locale>,
}

impl I18n {
    pub fn new(
        mut catalog: Catalog,
        default: Locale,
        supported: Vec<Locale>,
    ) -> Result<Self, I18nError> {
        check_setup(&catalog, &default, &supported)?;
        catalog.bind_fallback(default.clone());
        Ok(Self {
            catalog: Arc::new(catalog),
            default,
            supported,
        })
    }

    pub fn default_locale(&self) -> &Locale {
        &self.default
    }

    pub fn supported(&self) -> &[Locale] {
        &self.supported
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// 同一份目录的共享句柄：Livecell runtime 用它构造 page 与 `LivecellRuntime::language` 给出的 `Language`，render 之外取的文案因此同查应用目录。
    pub fn shared_catalog(&self) -> Arc<Catalog> {
        Arc::clone(&self.catalog)
    }

    pub fn negotiate(&self, inputs: LocaleInputs<'_>) -> Locale {
        negotiate(inputs, &self.supported, &self.default)
    }

    /// 对端节点或旧 cookie 带来的 locale 不在集合里时回到默认语言。
    pub fn admit(&self, locale: Locale) -> Locale {
        if self.supported.contains(&locale) {
            locale
        } else {
            self.default.clone()
        }
    }

    pub fn t(&self, locale: &Locale, key: &str) -> String {
        self.catalog.message(locale, key)
    }

    pub fn t_with(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> String {
        self.catalog.message_with(locale, key, args)
    }

    /// 可选 key：查不到返回 `None`，不计入缺 key。
    pub fn get(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> Option<String> {
        self.catalog.get(locale, key, args)
    }
}
