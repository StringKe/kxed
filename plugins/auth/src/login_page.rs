//! 服务端渲染页面的未登录跳转，对应 Laravel `auth` 中间件的 `redirectTo`：认证层把登记了登录页的 guard 上未登录的页面导航
//! 302 去登录页并带回原地址，接口请求仍得到 401 JSON，客户端据此自己处理。

use axum::extract::Request;
use axum::http::header::LOCATION;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_core::AppErr;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};

/// 回原地址的查询参数名，与 Fly 登录页和 `kxed_core::local_return_path` 的用法一致。
const RETURN_TO: &str = "return_to";

/// `return_to` 的取值整段编码进查询参数，只留 RFC 3986 的非保留字符。
const RETURN_TO_VALUE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// 只有 GET 与 HEAD 的页面导航才跳转：登录后跳回一个 POST 地址只会变成一次 GET，表单内容已经丢了，表单提交仍回 401。
pub(crate) fn is_navigation(request: &Request) -> bool {
    matches!(*request.method(), Method::GET | Method::HEAD)
        && kxed_core::accepts_html(request.headers())
}

/// 登录页地址加上回原地址参数：`target` 是原路径与查询串，整段编码进 `return_to`。认证层的 302 与 Livecell 结果页的登录出口
/// 都用它，登录页读到的参数因此只有这一种形状。
pub fn login_url(login: &str, target: &str) -> String {
    format!(
        "{login}?{RETURN_TO}={}",
        utf8_percent_encode(target, RETURN_TO_VALUE)
    )
}

/// 回跳地址先经 [`kxed_core::local_return_path`] 校验，再排除 `account_routes` 本身与段边界下的子路径，不合格时为 `None`。
/// 登录页与退出这类账户路由不能作回跳目标；认证层存原地址、`AuthSessions::take_intended` 与 Fly 的账户页都用这一个判定。
pub fn return_path<'a>(raw: &'a str, account_routes: &[&str]) -> Option<&'a str> {
    let path = kxed_core::local_return_path(raw)?;
    let route = path.split('?').next().unwrap_or(path);
    let account = account_routes.iter().any(|excluded| {
        route
            .strip_prefix(*excluded)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    });
    (!account).then_some(path)
}

pub(crate) fn login_redirect(login: &str, request: &Request) -> Response {
    let target = request
        .uri()
        .path_and_query()
        .map_or("/", |target| target.as_str());
    let location = login_url(login, target);
    match HeaderValue::from_str(&location) {
        Ok(value) => (StatusCode::FOUND, [(LOCATION, value)]).into_response(),
        Err(_) => AppErr::internal(format!(
            "guest redirect target {location:?} is not a valid Location header"
        ))
        .into_response(),
    }
}
