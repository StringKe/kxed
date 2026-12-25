//! API 弃用响应头：组内响应写 RFC 9745 `Deprecation` 与 RFC 8594 `Sunset`，已有的同名头不覆盖。

use super::Router;
use super::group::{GroupLayer, Grouped};
use kxed_core::http::Router as CoreRouter;
use kxed_core::http::middleware::map_response;
use kxed_core::http::{HeaderName, HeaderValue, Response};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const DEPRECATION: HeaderName = HeaderName::from_static("deprecation");
const SUNSET: HeaderName = HeaderName::from_static("sunset");
/// HTTP-date 只写得出 9999 年以内的时刻。
const HTTP_DATE_END_SECS: u64 = 253_402_300_800;

#[derive(Default)]
pub(super) struct Deprecation {
    since: Option<SystemTime>,
    sunset: Option<SystemTime>,
}

impl Router<Grouped> {
    /// 组内路径上的响应（含方法不符的 405 与组内中间件拒绝的）带 RFC 9745 的 `Deprecation: @<unix 秒>`，未匹配任何路由的 404 不带；下线时刻用 [`sunset`](Self::sunset) 给出。
    /// 只作用于这一组与其中嵌套的组，内层组的时刻优先，handler 自己写的同名头不覆盖；组里有 WebSocket 路由或没有路由时启动失败。
    /// ```
    /// use kxed::http::get;
    /// use std::time::{Duration, SystemTime};
    ///
    /// let mut router = kxed::http::Router::new();
    /// router.group("/v1", |v1| {
    ///     v1.deprecated(SystemTime::UNIX_EPOCH + Duration::from_secs(1_767_225_600))
    ///         .sunset(SystemTime::UNIX_EPOCH + Duration::from_secs(1_798_761_600))
    ///         .route("/orders", get(|| async { "orders" }));
    /// });
    /// ```
    pub fn deprecated(&mut self, since: SystemTime) -> &mut Self {
        self.deprecation.since = Some(since);
        self
    }

    /// 组内响应带 RFC 8594 的 `Sunset: <HTTP-date>`，表示这组 API 在 `at` 之后下线；与 [`deprecated`](Self::deprecated) 同一作用范围。
    /// 早于 `deprecated` 的时刻、1970 年之前或 9999 年之后是启动错误。
    pub fn sunset(&mut self, at: SystemTime) -> &mut Self {
        self.deprecation.sunset = Some(at);
        self
    }
}

impl Deprecation {
    pub(super) fn is_set(&self) -> bool {
        self.since.is_some() || self.sunset.is_some()
    }

    /// 包住整组的中间件；时刻写不成响应头时给出启动错误的原因。
    pub(super) fn layer(&self) -> Result<GroupLayer, String> {
        let mut headers = Vec::new();
        let since = self.since.map(unix_secs).transpose()?;
        if let Some(secs) = since {
            headers.push((DEPRECATION, header_value(format!("@{secs}"))?));
        }
        if let Some(at) = self.sunset {
            let secs = unix_secs(at)?;
            if secs >= HTTP_DATE_END_SECS {
                return Err("sunset must be before the year 10000".to_owned());
            }
            if since.is_some_and(|since| secs < since) {
                return Err("sunset must not be earlier than deprecated".to_owned());
            }
            headers.push((SUNSET, header_value(httpdate::fmt_http_date(at))?));
        }
        let headers = Arc::new(headers);
        Ok(Box::new(move |router: CoreRouter| {
            router.route_layer(map_response(move |response| {
                stamp(response, headers.clone())
            }))
        }))
    }
}

async fn stamp(mut response: Response, headers: Arc<Vec<(HeaderName, HeaderValue)>>) -> Response {
    for (name, value) in headers.iter() {
        if !response.headers().contains_key(name) {
            response.headers_mut().insert(name.clone(), value.clone());
        }
    }
    response
}

fn unix_secs(time: SystemTime) -> Result<u64, String> {
    time.duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .map_err(|_| "deprecated and sunset times must not be before 1970".to_owned())
}

fn header_value(text: String) -> Result<HeaderValue, String> {
    HeaderValue::try_from(text).map_err(|error| error.to_string())
}
