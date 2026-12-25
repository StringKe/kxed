//! handler 上写 `#[utoipa::path]`，`router.api(routes!(handler))` 同时登记路由与文档，[`OpenApiPlugin`] 在 `openapi.path` 返回文档 JSON；`Collection<T>`、`PageQuery`、`CursorQuery` 与 `AppErr` 带有 schema，可直接写进 `body` 与 `params`。
//! ```
//! use kxed_core::{AppErr, Collection, PageQuery};
//! use kxed_plugins::openapi::utoipa;
//!
//! #[utoipa::path(get, path = "/notes", params(PageQuery), responses(
//!     (status = 200, body = Collection<String>),
//!     (status = 400, body = AppErr),
//! ))]
//! async fn notes(page: PageQuery) -> Result<Collection<String>, AppErr> {
//!     Ok(Collection::paged(Vec::new(), 0, &page))
//! }
//!
//! let (_schemas, paths, _route): kxed_plugins::openapi::Routes = kxed_plugins::openapi::routes!(notes);
//! assert!(paths.get_path_item("/notes").is_some());
//! ```

mod asyncapi;
mod config;
mod document;
mod page;
mod plugin;
#[cfg(test)]
mod plugin_tests;
mod procedures;

pub use config::OpenApiConfig;
pub use document::{RouteDocs, methods};
pub use plugin::OpenApiPlugin;
pub use utoipa;

/// `routes!` 的产物：handler 引用的 schema、带文档的路径与 axum 方法路由，交给 `Router::api`。
pub type Routes = utoipa_axum::router::UtoipaMethodRouter;

#[doc(hidden)]
pub mod __private {
    pub use axum;
    pub use utoipa;
    pub use utoipa_axum;
}

/// 收集同一路径上写了 `#[utoipa::path]` 的 handler：`routes!(list, create)`。handler 合成同一个方法路由，所以不同路径分开写，`Router::api` 收到多条路径时报启动错误。应用不必自己依赖 `axum` 与 `utoipa-axum`。
#[macro_export]
macro_rules! routes {
    ($($handler:tt)*) => {{
        #[allow(unused_imports)]
        use $crate::openapi::__private::{axum, utoipa};
        $crate::openapi::__private::utoipa_axum::routes!($($handler)*)
    }};
}

pub use crate::routes;
