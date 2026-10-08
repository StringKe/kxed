//! 普通 HTTP/JSON handler 的 Fluent 文案与语言协商，不依赖 Livecell：`I18nPlugin` 从 `i18n.dir` 加载目录，
//! handler 参数 [`RequestLocale`] 按 `kxed_locale` cookie 与 `Accept-Language` 协商语言并取文案。
//!
//! ```
//! use axum::http::StatusCode;
//! use kxed_core::AppErr;
//! use kxed_plugin_i18n::{MessageArg, RequestLocale};
//!
//! async fn room(locale: RequestLocale) -> Result<String, AppErr> {
//!     let name = MessageArg::from("lobby");
//!     Err(AppErr::new(StatusCode::NOT_FOUND, locale.t_with("room-not-found", &[("room", name)]))
//!         .with_code("room_not_found"))
//! }
//! ```

#![cfg_attr(docsrs, feature(doc_cfg))]

mod config;
mod plugin;
mod request;

pub use config::I18nConfig;
pub use kxed_i18n::{
    load_dir, negotiate, Catalog, CatalogBuilder, I18n, I18nError, Locale, LocaleInputs,
    MessageArg, LOCALE_COOKIE, MAX_ACCEPT_LANGUAGE_BYTES, MAX_LOCALE_BYTES,
};
pub use plugin::{I18nCapability, I18nPlugin};
pub use request::{AppCtxI18n, RequestLocale};

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
