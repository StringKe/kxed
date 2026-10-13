//! 测试用的出站替身：按方法与 URL 模式回固定回包，记录每一个发出的请求供断言。

mod recorded;
mod response;

pub use recorded::RecordedRequest;
pub use response::FakeResponse;

use crate::{HttpResponse, OutboundErr};
use parking_lot::Mutex;
use reqwest::Method;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

type Respond = dyn Fn(&RecordedRequest) -> FakeResponse + Send + Sync;

/// 交给 `App::provide`、`PluginHarness::state` 或 [`HttpClient::fake`](crate::HttpClient::fake) 后，出站请求先按注册顺序匹配路由。
/// 没有路由匹配时照常发到网络；调用 [`HttpFake::prevent_stray`] 后改为返回 [`OutboundErr::Stray`]。clone 共用同一份路由与记录。
#[derive(Clone, Default)]
pub struct HttpFake {
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    routes: Mutex<Vec<Route>>,
    prevent_stray: AtomicBool,
    sent: Mutex<Vec<RecordedRequest>>,
}

struct Route {
    method: Method,
    pattern: String,
    respond: Arc<Respond>,
}

impl HttpFake {
    pub fn new() -> Self {
        Self::default()
    }

    /// `pattern` 与完整 URL（含 query）比较，`*` 匹配任意字符；`https://api.example.com/*` 匹配该 host 下的全部路径。
    pub fn route<F>(self, method: Method, pattern: &str, respond: F) -> Self
    where
        F: Fn(&RecordedRequest) -> FakeResponse + Send + Sync + 'static,
    {
        self.inner.routes.lock().push(Route {
            method,
            pattern: pattern.to_owned(),
            respond: Arc::new(respond),
        });
        self
    }

    /// 没有路由匹配的请求不再发到网络，返回 [`OutboundErr::Stray`]（500 `outbound_stray_request`）。
    pub fn prevent_stray(self) -> Self {
        self.inner.prevent_stray.store(true, Ordering::Release);
        self
    }

    /// 按发出顺序的全部请求，含没有路由匹配的；重试的每一次各记一条。
    pub fn sent(&self) -> Vec<RecordedRequest> {
        self.inner.sent.lock().clone()
    }

    #[track_caller]
    pub fn assert_sent(&self, matches: impl Fn(&RecordedRequest) -> bool) {
        let sent = self.sent();
        assert!(
            sent.iter().any(matches),
            "no recorded request matches; sent: {sent:#?}"
        );
    }

    #[track_caller]
    pub fn assert_not_sent(&self, matches: impl Fn(&RecordedRequest) -> bool) {
        let sent = self.sent();
        assert!(
            !sent.iter().any(matches),
            "a recorded request matches; sent: {sent:#?}"
        );
    }

    #[track_caller]
    pub fn assert_sent_count(&self, count: usize) {
        let sent = self.sent();
        assert_eq!(sent.len(), count, "sent: {sent:#?}");
    }

    #[track_caller]
    pub fn assert_nothing_sent(&self) {
        self.assert_sent_count(0);
    }

    /// `None` 表示交给网络。回包闭包在锁外调用，闭包里可以读这个 fake 的记录。
    pub(crate) fn answer(
        &self,
        request: &reqwest::Request,
        target: &str,
    ) -> Option<Result<HttpResponse, OutboundErr>> {
        let recorded = RecordedRequest::of(request);
        self.inner.sent.lock().push(recorded.clone());
        let respond = self
            .inner
            .routes
            .lock()
            .iter()
            .find(|route| route.method == recorded.method() && glob(&route.pattern, recorded.url()))
            .map(|route| route.respond.clone());
        match respond {
            Some(respond) => Some(respond(&recorded).into_outcome(target)),
            None if self.inner.prevent_stray.load(Ordering::Acquire) => {
                Some(Err(OutboundErr::Stray {
                    target: target.to_owned(),
                }))
            }
            None => None,
        }
    }
}

/// 只有 `*` 一种通配符；没有 `*` 时要求完全相等。
fn glob(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let mut middle: Vec<&str> = parts.collect();
    let Some(last) = middle.pop() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

#[cfg(test)]
mod tests {
    use super::glob;

    #[test]
    fn stars_match_any_run_and_plain_patterns_match_exactly() {
        let url = "https://api.example.com/v1/rate?pair=usd";
        assert!(glob("https://api.example.com/*", url));
        assert!(glob("*/v1/*", url));
        assert!(glob("https://*.example.com/v1/rate*", url));
        assert!(glob(url, url));
        assert!(!glob("https://api.example.com/v1/rate", url));
        assert!(!glob("https://api.example.com/v2/*", url));
        assert!(!glob("*rate?pair=eur", url));
        assert!(glob("*", ""));
        assert!(!glob("a*b*c", "acb"));
    }
}
