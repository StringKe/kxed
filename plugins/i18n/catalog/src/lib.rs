//! Fluent 文案目录与 BCP 47 语言协商，不依赖 kxed runtime。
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
mod dir;
mod locale;
mod negotiate;
#[cfg(test)]
mod tests;

pub use catalog::{Catalog, CatalogBuilder, MessageArg};
pub use dir::load_dir;
pub use locale::{Locale, MAX_LOCALE_BYTES};
pub use negotiate::{negotiate, LocaleInputs, LOCALE_COOKIE, MAX_ACCEPT_LANGUAGE_BYTES};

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
}

/// 目录、默认语言与可协商集合的组合。构造时校验每个可协商语言都有目录，查不到的 key 回落到默认语言。
#[derive(Debug)]
pub struct I18n {
    catalog: Catalog,
    default: Locale,
    supported: Vec<Locale>,
}

impl I18n {
    pub fn new(
        catalog: Catalog,
        default: Locale,
        supported: Vec<Locale>,
    ) -> Result<Self, I18nError> {
        if !supported.contains(&default) {
            return Err(I18nError::DefaultUnsupported(default.to_string()));
        }
        if let Some(missing) = supported.iter().find(|locale| !catalog.contains(locale)) {
            return Err(I18nError::MissingCatalog(missing.to_string()));
        }
        Ok(Self {
            catalog,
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

    pub fn negotiate(&self, inputs: LocaleInputs<'_>) -> Locale {
        negotiate(inputs, &self.supported, &self.default)
    }

    pub fn t(&self, locale: &Locale, key: &str) -> String {
        self.t_with(locale, key, &[])
    }

    pub fn t_with(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> String {
        self.catalog.message(locale, &self.default, key, args)
    }
}
