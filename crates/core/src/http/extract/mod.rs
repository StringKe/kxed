//! 请求提取器核心 trait（`FromRequestParts` / `FromRequest` / `Optional*`）。

mod body;
mod parts;
mod path;
mod path_de;
mod query;
pub mod rejection;

pub use super::body::{ConnectInfo, MatchedPath, OriginalUri, Request};
pub use body::{Form, Json};
pub use parts::{Extension, RawQuery, State};
pub(crate) use path::PathParams;
pub use path::{Path, RawPathSegments};
pub use query::Query;
pub use rejection::{ExtensionError, RawPathError};

use super::body::Body;
use super::response::IntoResponse;
use http::request::Parts;
use std::convert::Infallible;
use std::future::Future;

/// `FromRequest` 标记：通过 `FromRequestParts` 派生。
pub struct ViaParts;

/// `FromRequest` 标记：直接消费整个 `Request`（含 Body）。
pub struct ViaRequest;

/// 仅从请求头与扩展提取（不消费请求体）。
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not implement `FromRequestParts<{S}>`",
    label = "cannot extract `{Self}` from request parts"
)]
pub trait FromRequestParts<S>: Sized {
    type Rejection: IntoResponse;

    fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send;
}

/// 从完整请求提取（可消费请求体，仅限 handler 最后一个参数）。
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not implement `FromRequest<{S}>`",
    label = "cannot extract `{Self}` from request"
)]
pub trait FromRequest<S, M = ViaRequest>: Sized {
    type Rejection: IntoResponse;

    fn from_request(
        req: Request,
        state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send;
}

impl<S, T> FromRequest<S, ViaParts> for T
where
    S: Send + Sync,
    T: FromRequestParts<S>,
{
    type Rejection = T::Rejection;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let (mut parts, _body) = req.into_parts();
        T::from_request_parts(&mut parts, state).await
    }
}

/// 可选请求头/扩展提取器，驱动 `Option<T>` 的 `FromRequestParts` 实现。
pub trait OptionalFromRequestParts<S>: Sized {
    type Rejection: IntoResponse;

    fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> impl Future<Output = Result<Option<Self>, Self::Rejection>> + Send;
}

/// 可选完整请求提取器，驱动 `Option<T>` 的 `FromRequest` 实现。
pub trait OptionalFromRequest<S, M = ViaRequest>: Sized {
    type Rejection: IntoResponse;

    fn from_request(
        req: Request,
        state: &S,
    ) -> impl Future<Output = Result<Option<Self>, Self::Rejection>> + Send;
}

impl<S, T> OptionalFromRequest<S, ViaParts> for T
where
    S: Send + Sync,
    T: OptionalFromRequestParts<S>,
{
    type Rejection = T::Rejection;

    async fn from_request(req: Request, state: &S) -> Result<Option<Self>, Self::Rejection> {
        let (mut parts, _body) = req.into_parts();
        T::from_request_parts(&mut parts, state).await
    }
}

impl<S, T> FromRequestParts<S> for Option<T>
where
    S: Send + Sync,
    T: OptionalFromRequestParts<S>,
{
    type Rejection = T::Rejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        T::from_request_parts(parts, state).await
    }
}

impl<S, T> FromRequest<S> for Option<T>
where
    S: Send + Sync,
    T: OptionalFromRequest<S, ViaRequest>,
{
    type Rejection = T::Rejection;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        T::from_request(req, state).await
    }
}

impl<S, T> FromRequestParts<S> for Result<T, T::Rejection>
where
    S: Send + Sync,
    T: FromRequestParts<S>,
{
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Ok(T::from_request_parts(parts, state).await)
    }
}

impl<S, T> FromRequest<S> for Result<T, T::Rejection>
where
    S: Send + Sync,
    T: FromRequest<S, ViaRequest>,
{
    type Rejection = Infallible;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        Ok(T::from_request(req, state).await)
    }
}

impl<S: Send + Sync> FromRequest<S> for Request {
    type Rejection = Infallible;

    async fn from_request(req: Request, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(req)
    }
}

impl<S: Send + Sync> FromRequest<S> for Body {
    type Rejection = Infallible;

    async fn from_request(req: Request, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(req.into_body())
    }
}
