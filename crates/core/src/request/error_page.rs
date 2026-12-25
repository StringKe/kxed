//! 浏览器 HTML 错误页协商的共享内核：`Accept` 偏好判定、可替换错误响应判定与 HTML 响应头替换。
//! `kxed` 默认兜底错误页与 `templates::ErrorPages` 共同复用，仅各自提供模板或兜底页渲染回调。

use crate::AppErrCode;
use crate::http::body::Body;
use crate::http::header::{ACCEPT, CONTENT_LENGTH, CONTENT_TYPE, VARY};
use crate::http::response::Response;
use crate::http::{HeaderMap, HeaderValue, StatusCode};

const X_REQUEST_ID: &str = "x-request-id";

/// 渲染浏览器错误页时可安全暴露的元信息（不含内部 `AppErr` message）。
#[derive(Clone, Copy, Debug)]
pub struct ErrorPageMeta<'a> {
    pub status: StatusCode,
    pub code: Option<&'a str>,
    pub request_id: Option<&'a str>,
}

/// `text/html` 的 q 值不低于其他任何具体媒体类型时才算首选；通配（`*/*`、`text/*`）不参与比较。
pub fn prefers_html(headers: &HeaderMap) -> bool {
    let (mut html, mut other) = (0.0_f32, 0.0_f32);
    let items = headers
        .get_all(ACCEPT)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','));
    for item in items {
        let mut parts = item.split(';');
        let media = parts.next().unwrap_or_default().trim();
        let quality = parts
            .filter_map(|parameter| {
                let (name, value) = parameter.split_once('=')?;
                name.trim().eq_ignore_ascii_case("q").then(|| value.trim())
            })
            .find_map(|value| value.parse::<f32>().ok())
            .unwrap_or(1.0);
        if media.eq_ignore_ascii_case("text/html") {
            html = html.max(quality);
        } else if !media.is_empty() && !media.ends_with("/*") {
            other = other.max(quality);
        }
    }
    html > 0.0 && html >= other
}

/// 只换尚未渲染为 HTML 的 4xx/5xx 错误响应；handler 自己渲染的错误页原样发出。
pub fn is_replaceable_error(response: &Response) -> bool {
    let status = response.status();
    if !status.is_client_error() && !status.is_server_error() {
        return false;
    }
    !is_html_content_type(response.headers())
}

/// 同一错误响应按 `Accept` 返回不同表示时，追加 `Vary: accept` 防止共享缓存串用。
pub fn append_vary_accept(response: &mut Response) {
    response
        .headers_mut()
        .append(VARY, HeaderValue::from_static("accept"));
}

/// 提取 `status`、`AppErrCode` 与 `request_id` 并调用 `render` 替换错误响应体。
/// 当 `head_only` 为 `true` 时直接替换为空响应体并设置 HTML 头；`render` 返回 `None` 时原样保留原响应。
pub fn replace_with_html_error(
    response: Response,
    request_id: Option<&str>,
    head_only: bool,
    render: impl FnOnce(ErrorPageMeta<'_>) -> Option<String>,
) -> Response {
    let body = if head_only {
        Body::empty()
    } else {
        let status = response.status();
        let code = response
            .extensions()
            .get::<AppErrCode>()
            .map(AppErrCode::as_str);
        let header_rid = response
            .headers()
            .get(X_REQUEST_ID)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let meta = ErrorPageMeta {
            status,
            code,
            request_id: request_id.or(header_rid.as_deref()),
        };
        let Some(html) = render(meta) else {
            return response;
        };
        Body::from(html)
    };
    let (mut parts, _unsent) = response.into_parts();
    parts.headers.remove(CONTENT_LENGTH);
    parts.headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    Response::from_parts(parts, body)
}

fn is_html_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            let media = value.split(';').next().unwrap_or_default().trim();
            media.eq_ignore_ascii_case("text/html")
        })
}

#[cfg(test)]
mod tests {
    use super::prefers_html;
    use crate::http::HeaderMap;
    use crate::http::header::ACCEPT;

    fn prefers(values: &[&str]) -> bool {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(ACCEPT, value.parse().unwrap());
        }
        prefers_html(&headers)
    }

    #[test]
    fn error_pages_follow_the_first_choice_of_accept() {
        assert!(prefers(&[
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"
        ]));
        assert!(prefers(&["application/json;q=0.5", "Text/HTML"]));
        assert!(!prefers(&[]));
        assert!(!prefers(&["*/*"]));
        assert!(!prefers(&["application/json"]));
        assert!(!prefers(&["application/json, text/html;q=0.9"]));
        assert!(!prefers(&["text/html;q=0"]));
    }
}
