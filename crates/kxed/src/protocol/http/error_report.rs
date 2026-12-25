//! 传输层产生的错误事件：HTTP 5xx 与 HTTP、WebSocket、TCP、UDP handler 的 panic。
//! 事件只带分类与定位字段，`AppErr` 的 message 由业务填写，可能含用户数据，不进入事件。

use kxed_core::report::{ErrorEvent, ErrorOrigin, report_error};

/// 响应头产生时读到的 5xx 事实；`origin` 是 `AppErr::internal` 与 `?` 转换记下的源码位置。
pub(crate) struct ServerError<'a> {
    pub(crate) status: kxed_core::http::StatusCode,
    pub(crate) code: Option<&'a str>,
    pub(crate) origin: Option<kxed_core::AppErrOrigin>,
}

/// handler panic 产生的 500 已由 [`handler_panicked`] 上报一次，调用方据此跳过这一条。
pub(crate) fn server_error(
    method: &kxed_core::http::Method,
    route: &str,
    error: &ServerError<'_>,
    request_id: &str,
) {
    report_error(|| {
        let location = error.origin.map(|origin| origin.to_string());
        ErrorEvent::new(ErrorOrigin::Http {
            method: method.as_str().to_owned(),
            route: route.to_owned(),
            status: error.status.as_u16(),
        })
        .code(error.code)
        .location(location.as_deref())
        .request_id(Some(request_id))
    });
}

/// `protocol` 是 `http`、`websocket`、`tcp`、`udp` 等，与 `kxed_handler_panic_total` 日志的字段一致。
pub(crate) fn handler_panicked(
    protocol: &'static str,
    location: Option<&str>,
    request_id: Option<&str>,
) {
    report_error(|| {
        ErrorEvent::new(ErrorOrigin::Panic { surface: protocol })
            .location(location)
            .request_id(request_id)
    });
}
