//! 服务端渲染页面的未登录跳转：认证层将已登记登录页的 guard 下未登录的 HTML GET/HEAD 导航 302 重定向至登录页并附带 `return_to`，API 与非导航请求保持返回 401。

#[cfg(feature = "auth-session")]
pub(crate) mod intended;

use kxed_core::AppErr;
use kxed_core::http::header::LOCATION;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderValue, Method, Request, StatusCode};
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};

const RETURN_TO: &str = "return_to";

/// 登录页按解码形式登记，写入 `Location` 前对 RFC 3986 path 非法字符与字面 `%` 做百分号编码，保证非 ASCII 路径输出合法 ASCII 头。
const LOGIN_PATH: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

/// 仅对接受 HTML 的浏览器 GET/HEAD 页面导航重定向，表单 POST、AJAX/XHR 与非导航 fetch 保持返回 401。
pub(crate) fn is_navigation(request: &Request) -> bool {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return false;
    }
    let headers = request.headers();
    if headers
        .get("x-requested-with")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("xmlhttprequest"))
    {
        return false;
    }
    if headers
        .get("sec-fetch-mode")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| !v.eq_ignore_ascii_case("navigate"))
    {
        return false;
    }
    kxed_core::accepts_html(headers)
}

/// 拼接带 `return_to` 查询参数的登录页地址：`login` 按路径规则百分号编码，`target`（原路径与查询串）整段编码进 `return_to`。
pub fn login_url(login: &str, target: &str) -> String {
    format!(
        "{}?{RETURN_TO}={}",
        utf8_percent_encode(login, LOGIN_PATH),
        kxed_utils::codec::encode_url_component(target)
    )
}

fn location_header(location: &str) -> Result<HeaderValue, AppErr> {
    HeaderValue::from_str(location).map_err(|_| {
        AppErr::wiring(format!(
            "guest redirect target {location:?} is not a valid Location header"
        ))
    })
}

/// 用 [`kxed_core::local_return_path`] 校验站内回跳路径，并排除 `account_routes` 及其段边界下的子路径。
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
    login_redirect_with_status(login, request, StatusCode::FOUND)
}

pub(crate) fn login_redirect_with_status(
    login: &str,
    request: &Request,
    status: StatusCode,
) -> Response {
    let target = request
        .uri()
        .path_and_query()
        .map_or("/", |target| target.as_str());
    match location_header(&login_url(login, target)) {
        Ok(value) => (status, [(LOCATION, value)]).into_response(),
        Err(error) => error.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::{location_header, login_url};
    use kxed_core::{CallFailure, FailureClass};

    #[test]
    fn a_non_ascii_login_page_is_a_valid_location() {
        let location = login_url("/登录", "/orders?tab=open");
        assert_eq!(
            location,
            "/%E7%99%BB%E5%BD%95?return_to=%2Forders%3Ftab%3Dopen"
        );
        let header = location_header(&location).unwrap();
        assert_eq!(header.to_str().unwrap(), location);
        assert_eq!(login_url("/100%", "/"), "/100%25?return_to=%2F");
        assert_eq!(
            login_url("/a\\b|[c]^", "/"),
            "/a%5Cb%7C%5Bc%5D%5E?return_to=%2F",
            "a browser reads a literal backslash as a slash and requests another path"
        );
    }

    #[test]
    fn an_invalid_location_is_a_settled_wiring_error() {
        let error = location_header("/sign-in\n").unwrap_err();
        assert_eq!(
            error.status(),
            kxed_core::http::StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(error.class(), FailureClass::Settled);
        assert!(!error.may_have_executed());
    }
}
