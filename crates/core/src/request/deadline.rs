use axum::http::HeaderValue;
use parking_lot::Mutex;
use std::sync::Arc;

type SetCookieSource = Box<dyn Fn() -> Option<HeaderValue> + Send + Sync>;

/// 请求期限层放进请求扩展的槽。期限到期时内层 future 连同其中的响应处理一起被丢弃，
/// 内层登记的取值函数在这时给出仍须下发的 `Set-Cookie`，由期限层写到它返回的响应上。
#[derive(Clone, Default)]
pub struct DeadlineSetCookie(Arc<Mutex<Option<SetCookieSource>>>);

impl DeadlineSetCookie {
    pub fn register(&self, source: impl Fn() -> Option<HeaderValue> + Send + Sync + 'static) {
        *self.0.lock() = Some(Box::new(source));
    }

    pub fn take(&self) -> Option<HeaderValue> {
        let source = self.0.lock().take()?;
        source()
    }
}
