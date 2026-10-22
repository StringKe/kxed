//! HTTP/JSON handler 的 Fluent 文案与请求语言协商：`I18nPlugin` 从 `i18n.dir` 加载目录，handler 参数 [`RequestLanguage`] 按 `kxed_locale` cookie 与
//! `Accept-Language` 在 `i18n.supported` 里协商语言并取文案；Livecell 读同一份 `i18n.*`，页面与 API 对同一个请求选出同一种语言。
//!
//! ```
//! use axum::http::StatusCode;
//! use kxed_core::AppErr;
//! use kxed_plugin_i18n::{MessageArg, RequestLanguage};
//!
//! async fn room(language: RequestLanguage) -> Result<String, AppErr> {
//!     let name = MessageArg::from("lobby");
//!     Err(AppErr::new(StatusCode::NOT_FOUND, language.t_with("room-not-found", &[("room", name)]))
//!         .with_code("room_not_found"))
//! }
//! ```

#![cfg_attr(docsrs, feature(doc_cfg))]

mod config;
mod ctx;
mod metrics;
mod plugin;
mod request;
mod validation;

pub use config::I18nConfig;
pub use ctx::AppCtxI18n;
pub use kxed_i18n::{
    check_setup, cookie_locale, load_dir, locale_set_cookie, negotiate, Catalog, CatalogBuilder,
    DateLength, I18n, I18nError, Language, Locale, LocaleInputs, MessageArg, PageLanguage,
    LOCALE_COOKIE, LOCALE_COOKIE_MAX_AGE, MAX_ACCEPT_LANGUAGE_BYTES, MAX_LOCALE_BYTES,
};
pub use metrics::render_metrics;
pub use plugin::{I18nCapability, I18nPlugin};
pub use request::{LanguageSetup, LocaleCookie, RequestLanguage};

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
