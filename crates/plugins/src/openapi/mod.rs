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

/// `routes!` 的产物：handler 引用的 schema、带文档的路径与原生方法路由，交给 `Router::api`。
pub type Routes<S = ()> = (
    Vec<(
        String,
        utoipa::openapi::RefOr<utoipa::openapi::schema::Schema>,
    )>,
    utoipa::openapi::path::Paths,
    kxed_core::http::MethodRoute<S>,
);

#[doc(hidden)]
pub mod __private {
    pub use kxed_core::http;
    pub use pastey::paste;
    pub use utoipa;

    pub fn http_method_to_filter(method: &utoipa::openapi::HttpMethod) -> http::MethodFilter {
        match method {
            utoipa::openapi::HttpMethod::Get => http::MethodFilter::GET,
            utoipa::openapi::HttpMethod::Put => http::MethodFilter::PUT,
            utoipa::openapi::HttpMethod::Post => http::MethodFilter::POST,
            utoipa::openapi::HttpMethod::Head => http::MethodFilter::HEAD,
            utoipa::openapi::HttpMethod::Patch => http::MethodFilter::PATCH,
            utoipa::openapi::HttpMethod::Trace => http::MethodFilter::TRACE,
            utoipa::openapi::HttpMethod::Delete => http::MethodFilter::DELETE,
            utoipa::openapi::HttpMethod::Options => http::MethodFilter::OPTIONS,
        }
    }
}

/// 收集同一路径上写了 `#[utoipa::path]` 的 handler：`routes!(list, create)`。handler 合成同一个方法路由，所以不同路径分开写，`Router::api` 收到多条路径时报启动错误。
#[macro_export]
macro_rules! routes {
    ( $( $( $handler:ident )::+ ),+ $(,)? ) => {{
        let mut paths = $crate::openapi::__private::utoipa::openapi::path::Paths::new();
        let mut schemas = Vec::<(
            String,
            $crate::openapi::__private::utoipa::openapi::RefOr<
                $crate::openapi::__private::utoipa::openapi::schema::Schema,
            >,
        )>::new();
        let mut method_router = $crate::openapi::__private::http::MethodRoute::new();
        $(
            let (path, item, types) = $crate::routes!(@resolve_types $( $handler )::+ : schemas);
            method_router = types.iter().fold(
                method_router,
                |router, path_type| {
                    router.on(
                        $crate::openapi::__private::http_method_to_filter(path_type),
                        $( $handler )::+,
                    )
                },
            );
            paths.add_path_operation(&path, types, item);
        )+
        (schemas, paths, method_router)
    }};
    ( @resolve_types $( $handler:ident )::+ : $schemas:tt ) => {{
        let path = $crate::routes!( @path [path()] of $( $handler )::+ );
        let mut operation = $crate::routes!( @path [operation()] of $( $handler )::+ );
        let types = $crate::routes!( @path [methods()] of $( $handler )::+ );
        let tags = $crate::routes!( @path [tags()] of $( $handler )::+ );
        $crate::routes!( @path [schemas(&mut $schemas)] of $( $handler )::+ );
        if !tags.is_empty() {
            let operation_tags = operation.tags.get_or_insert(Vec::new());
            operation_tags.extend(tags.iter().map(::std::string::ToString::to_string));
        }
        (path, operation, types)
    }};
    ( @path $op:tt of $part:ident $( :: $tt:ident )* ) => {
        $crate::routes!( $op : [ $part $( $tt )* ] )
    };
    ( $op:tt : [ $first:tt $( $rest:tt )* ] $( $rev:tt )* ) => {
        $crate::routes!( $op : [ $( $rest )* ] $first $( $rev )* )
    };
    ( $op:tt : [] $first:tt $( $rest:tt )* ) => {
        $crate::routes!( @inverse $op : $first $( $rest )* )
    };
    ( @inverse $op:tt : $tt:tt $( $rest:tt )* ) => {
        $crate::routes!( @rev $op : $tt [ $( $rest )* ] )
    };
    ( @rev $op:tt : $tt:tt [ $first:tt $( $rest:tt )* ] $( $reversed:tt )* ) => {
        $crate::routes!( @rev $op : $tt [ $( $rest )* ] $first $( $reversed )* )
    };
    ( @rev [$op:ident $( $args:tt )* ] : $handler:tt [] $( $tt:tt )* ) => {{
        #[allow(unused_imports)]
        use $crate::openapi::__private::utoipa::{
            Path,
            __dev::{SchemaReferences, Tags},
        };
        $crate::openapi::__private::paste! {
            $( $tt :: )* [<__path_ $handler>]::$op $( $args )*
        }
    }};
    ( ) => {};
}

pub use crate::routes;
