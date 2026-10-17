//! 服务端渲染页面的未登录跳转，对应 Laravel `auth` 中间件的 `redirectTo` 与 `redirectGuestsTo`：
//! 浏览器导航到要求登录的页面时 302 去登录页，接口请求仍得到 401 JSON，客户端据此自己处理。

use axum::extract::Request;
use axum::http::header::{ACCEPT, LOCATION};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_core::{AppCtx, AppErr};
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};

/// `next` 的取值整段编码进查询参数，只留 RFC 3986 的非保留字符。
const NEXT_VALUE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// 路由 layer：primary guard 没有身份时，`Accept` 含 `text/html` 的请求 302 到 `login`，GET 与 HEAD 带上
/// `next=<原路径与查询串>`；其余请求返回 401 `unauthorized`，认证存储不可用时返回 503，都不跳转。
/// 页面路由要处在 `auth.anonymous_paths` 或 `default_policy = "anonymous"` 之下，`required` 路径在进入路由前就回 401。
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
pub fn redirect_guests_to(login: impl Into<String>) -> RedirectGuests {
    RedirectGuests {
        login: Arc::from(login.into()),
    }
}

/// [`redirect_guests_to`] 返回的 layer。
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
#[derive(Clone, Debug)]
pub struct RedirectGuests {
    login: Arc<str>,
}

impl<S> Layer<S> for RedirectGuests {
    type Service = RedirectGuestsService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        RedirectGuestsService {
            inner,
            login: Arc::clone(&self.login),
        }
    }
}

/// [`RedirectGuests`] 包住的 service：有身份时调用内层，否则回跳转或错误响应。
#[derive(Clone, Debug)]
pub struct RedirectGuestsService<S> {
    inner: S,
    login: Arc<str>,
}

impl<S> Service<Request> for RedirectGuestsService<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let clone = self.inner.clone();
        let mut ready = std::mem::replace(&mut self.inner, clone);
        // 请求体不是 Sync，上下文与跳转地址在进入 future 之前取出。
        let ctx = AppCtx::from_extensions(request.extensions());
        let location = wants_html(&request).then(|| login_location(&self.login, "next", &request));
        Box::pin(async move {
            match admit(ctx).await {
                Ok(()) => ready.call(request).await,
                Err(error) if error.status() == StatusCode::UNAUTHORIZED => Ok(match location {
                    Some(location) => found(&location),
                    None => error.into_response(),
                }),
                Err(error) => Ok(error.into_response()),
            }
        })
    }
}

async fn admit(ctx: Result<AppCtx, AppErr>) -> Result<(), AppErr> {
    ctx?.require_identity().await.map(drop)
}

/// 浏览器的页面导航与表单提交都在 `Accept` 里列出 `text/html`；`fetch`、curl 与 API 客户端不列，拿到 401。
pub(crate) fn wants_html(request: &Request) -> bool {
    request
        .headers()
        .get_all(ACCEPT)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| {
            value
                .split(',')
                .any(|item| item.trim().starts_with("text/html"))
        })
}

/// 只有 GET 与 HEAD 带回原地址：登录后跳回一个 POST 地址只会变成一次 GET，表单内容已经丢了。
pub(crate) fn login_location(login: &str, parameter: &str, request: &Request) -> String {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return login.to_owned();
    }
    let target = request
        .uri()
        .path_and_query()
        .map_or("/", |target| target.as_str());
    let separator = if login.contains('?') { '&' } else { '?' };
    format!(
        "{login}{separator}{parameter}={}",
        utf8_percent_encode(target, NEXT_VALUE)
    )
}

pub(crate) fn found(location: &str) -> Response {
    match HeaderValue::from_str(location) {
        Ok(value) => (StatusCode::FOUND, [(LOCATION, value)]).into_response(),
        Err(_) => AppErr::internal(format!(
            "guest redirect target {location:?} is not a valid Location header"
        ))
        .into_response(),
    }
}
