//! HTTP/JSON handler 的 Fluent 文案与请求语言协商：`I18nPlugin` 从 `i18n.dir` 加载目录，handler 参数 [`RequestLanguage`] 按 `kxed_locale` cookie 与 `Accept-Language` 在 `i18n.supported` 里协商语言并取文案；Livecell 读同一份 `i18n.*`，页面与 API 对同一个请求选出同一种语言。
//!
//! ```
//! use kxed_core::http::StatusCode;
//! use kxed_core::AppErr;
//! use kxed_plugins::i18n::{MessageArg, RequestLanguage};
//!
//! async fn room(language: RequestLanguage) -> Result<String, AppErr> {
//!     let name = MessageArg::from("lobby");
//!     Err(AppErr::new(StatusCode::NOT_FOUND, language.t_with("room-not-found", &[("room", name)]))
//!         .with_code("room_not_found"))
//! }
//! ```

mod commands;
mod config;
mod ctx;
#[cfg(feature = "i18n-db")]
mod db;
mod loader;
mod metrics;
mod notification;
mod plugin;
mod preferred;
#[cfg(feature = "i18n-delivery")]
mod release;
#[cfg(all(test, feature = "i18n-delivery"))]
mod release_tests;
mod reload;
mod request;
#[cfg(test)]
mod request_tests;
mod route_policy;
#[cfg(test)]
mod route_policy_tests;
mod setup;
pub(crate) mod sites;
mod trace;
mod validation;

#[cfg(feature = "i18n-db")]
#[cfg_attr(docsrs, doc(cfg(feature = "i18n-db")))]
pub use config::I18nDbConfig;
pub use config::{I18nConfig, LocaleNegotiation, SiteI18nConfig};
pub use ctx::AppCtxI18n;
#[cfg(feature = "i18n-db")]
#[cfg_attr(docsrs, doc(cfg(feature = "i18n-db")))]
pub use db::{
    DynamicTranslations, I18nTables, SqlTranslationStore, TRANSLATIONS_TABLE,
    TRANSLATIONS_TABLE_SUFFIX, TranslationEntry, TranslationStore, TranslationStoreFuture,
    TranslationUpdated, translations_migrations, translations_migrations_for,
};
pub use kxed_i18n::{
    Catalog, CatalogBuilder, CatalogLookup, DateLength, I18n, I18nError, I18nIntegrityReport,
    LOCALE_COOKIE, LOCALE_COOKIE_MAX_AGE, Language, Locale, LocaleInputs, LocaleKeyIssue,
    MAX_ACCEPT_LANGUAGE_BYTES, MAX_LOCALE_BYTES, MessageArg, MessageEntry, MessageSourceIssue,
    MessageSourceProblem, NumberOptions, OverlayCatalog, PageLanguage, PlaceholderMismatch,
    PluralKind, SyntaxIssue, TextDirection, check_catalog_integrity, check_message_sources,
    check_setup, cookie_locale, cookie_locale_named, load_dir, locale_set_cookie,
    locale_set_cookie_named, negotiate, read_messages, validate_message_ftl, write_messages,
};
pub use metrics::render_metrics;
pub use notification::{NotificationLocale, RenderedNotification};
#[cfg(feature = "livecell")]
pub(crate) use plugin::resolve_cookie_name;
pub use plugin::{I18nCapability, I18nPlugin};
pub use preferred::PreferredLocale;
#[cfg(feature = "i18n-delivery")]
#[cfg_attr(docsrs, doc(cfg(feature = "i18n-delivery")))]
pub use release::{
    DEFAULT_MESSAGE_PACK_ID, MessageRelease, MessageReleaseError, MessageTarget, publish_messages,
    restore_messages,
};
pub use request::{LocaleCookie, RequestLanguage};
pub use route_policy::{RouteLocaleRule, build_locale_prefix_redirect, extract_path_locale};
pub use setup::LanguageSetup;
pub use sites::SiteI18n;

#[cfg(doctest)]
mod readme_examples {}

pub(crate) fn configured_cookie<'a>(
    headers: &'a kxed_core::http::HeaderMap,
    cookie_name: &str,
) -> Option<&'a str> {
    headers
        .get_all(kxed_core::http::header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|raw| cookie_locale_named(raw, cookie_name))
}
