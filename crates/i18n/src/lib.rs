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

mod args;
mod catalog;
mod check;
mod cookie;
mod dir;
mod direction;
mod export;
mod format;
mod ftl;
mod language;
mod locale;
mod negotiate;
mod overlay;
mod source_check;
#[cfg(test)]
mod tests;

pub use args::MessageArg;
pub use catalog::{Catalog, CatalogBuilder};
pub use check::{
    check_catalog_integrity, I18nIntegrityReport, LocaleKeyIssue, PlaceholderMismatch, SyntaxIssue,
};
pub use cookie::{
    cookie_locale, cookie_locale_named, locale_set_cookie, locale_set_cookie_named, LOCALE_COOKIE,
    LOCALE_COOKIE_MAX_AGE,
};
pub use dir::load_dir;
pub use direction::TextDirection;
pub use format::{DateLength, NumberOptions, PluralKind};
pub use ftl::{read_messages, write_messages, MessageEntry};
pub use language::{Language, PageLanguage};
pub use locale::{Locale, MAX_LOCALE_BYTES};
pub use negotiate::{negotiate, LocaleInputs, MAX_ACCEPT_LANGUAGE_BYTES};
pub use overlay::{validate_message_ftl, CatalogLookup, OverlayCatalog};
pub use source_check::{check_message_sources, MessageSourceIssue, MessageSourceProblem};

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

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
    #[error("i18n storage operation `{operation}` failed: {message}")]
    Storage { operation: String, message: String },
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
    lookup: RwLock<Arc<dyn CatalogLookup>>,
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
        let catalog = Arc::new(catalog);
        let lookup: Arc<dyn CatalogLookup> = Arc::clone(&catalog) as Arc<dyn CatalogLookup>;
        Ok(Self {
            catalog,
            lookup: RwLock::new(lookup),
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

    /// 读取当前生效的文案查找视图；未安装动态覆盖层时指向静态 [`Catalog`]。
    pub fn lookup(&self) -> Arc<dyn CatalogLookup> {
        Arc::clone(&self.lookup.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// 运行期热替换 [`I18n`] 自身的文案查找视图，用于自定义动态目录实现。
    pub fn set_lookup(&self, lookup: Arc<dyn CatalogLookup>) {
        *self.lookup.write().unwrap_or_else(|e| e.into_inner()) = lookup;
    }

    /// 热安装 [`OverlayCatalog`]：同时同步底层的共享 [`Catalog`] 覆盖层，使 `RequestLanguage` 与页面组件一并立即生效。
    pub fn set_overlay(&self, overlay: Arc<OverlayCatalog>) {
        self.catalog.install_overlay(Some(overlay.layer()));
        *self.lookup.write().unwrap_or_else(|e| e.into_inner()) = overlay;
    }

    /// 清除动态覆盖层，恢复纯静态基础目录。
    pub fn clear_overlay(&self) {
        self.catalog.install_overlay(None);
        let base: Arc<dyn CatalogLookup> = Arc::clone(&self.catalog) as Arc<dyn CatalogLookup>;
        *self.lookup.write().unwrap_or_else(|e| e.into_inner()) = base;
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
        self.lookup().message(locale, key)
    }

    pub fn t_with(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> String {
        self.lookup().message_with(locale, key, args)
    }

    /// 按显式 BCP 47 语言标签查文案；标签非法或未在支持列表中时安全回退到默认语种，再走词库回退链。
    pub fn t_for(&self, locale: &str, key: &str) -> String {
        self.t_for_with(locale, key, &[])
    }

    /// 按显式 BCP 47 语言标签与插值参数查文案；标签非法或未在支持列表中时安全回退到默认语种，再走词库回退链。
    pub fn t_for_with(&self, locale: &str, key: &str, args: &[(&str, MessageArg)]) -> String {
        let resolved = self.resolve_tag(locale);
        self.t_with(&resolved, key, args)
    }

    fn resolve_tag(&self, locale: &str) -> Locale {
        let Ok(parsed) = Locale::parse(locale) else {
            return self.default.clone();
        };
        if self.supported.contains(&parsed) {
            return parsed;
        }
        self.negotiate(LocaleInputs {
            path: Some(parsed.as_str()),
            ..LocaleInputs::default()
        })
    }

    /// 可选 key：查不到返回 `None`，不计入缺 key。
    pub fn get(&self, locale: &Locale, key: &str, args: &[(&str, MessageArg)]) -> Option<String> {
        self.lookup().get(locale, key, args)
    }

    /// 按前缀导出该语种及回退链中的纯静态格式化文案，供前端 JS 消费（跳过含 `$var` 外部变量的动态条目）。
    pub fn export_prefix(&self, locale: &Locale, prefix: &str) -> BTreeMap<String, String> {
        self.catalog.export_prefix(locale, prefix)
    }

    /// 按显式 BCP 47 语言标签与前缀导出纯静态格式化文案；标签非法或未在支持列表中时安全回退到默认语种。
    pub fn export_prefix_for(&self, locale_tag: &str, prefix: &str) -> BTreeMap<String, String> {
        let resolved = self.resolve_tag(locale_tag);
        self.export_prefix(&resolved, prefix)
    }
}

#[cfg(test)]
mod property_tests {
    use super::*;

    #[test]
    fn proptest_i18n_locale_parse_and_negotiate_never_panic_and_round_trip() {
        let supported = ["en", "zh-CN", "fr-CA"].map(|tag| Locale::parse(tag).expect("fixed tag"));
        let default = supported[0].clone();

        let mut state: u64 = 0x9088_7816_0001;
        let mut next = || {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        };
        let alphabet: &[u8] =
            b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_.,;=* /\0";

        let mut gen_str = |max_len: usize| -> String {
            let len = (next() as usize) % (max_len + 1);
            (0..len)
                .map(|_| alphabet[(next() as usize) % alphabet.len()] as char)
                .collect()
        };

        for case in 0..256u64 {
            let path = gen_str(24);
            let cookie = gen_str(40);
            let viewer = gen_str(24);
            let accept = gen_str(48);

            let chosen = negotiate(
                LocaleInputs {
                    path: Some(&path),
                    cookie: Some(&cookie),
                    viewer: Some(&viewer),
                    accept_language: Some(&accept),
                },
                &supported,
                &default,
            );
            assert!(
                supported.contains(&chosen),
                "case={case}: negotiated locale `{chosen}` not in supported set"
            );

            for raw in [&path, &cookie, &viewer] {
                if let Ok(parsed) = Locale::parse(raw) {
                    assert_eq!(
                        Locale::parse(parsed.as_str()).ok(),
                        Some(parsed.clone()),
                        "case={case}: locale `{parsed}` must round-trip"
                    );
                    let header = format!("theme=dark; kxed_locale={parsed}; kxed_locale=en");
                    assert_eq!(cookie_locale(&header), Some(parsed.as_str()));
                }
            }
        }
    }
}

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
