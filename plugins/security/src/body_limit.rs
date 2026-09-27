use axum::body::Body;
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use axum::BoxError;
use http_body_util::{BodyExt, LengthLimitError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// 区分安全层自己的 413 与业务 handler 返回的 413，后者不计入 `body_limit`。
#[derive(Clone, Default)]
pub(crate) struct BodyLimitProbe(Arc<ProbeState>);

#[derive(Default)]
struct ProbeState {
    passed_limit: AtomicBool,
    exceeded: AtomicBool,
}

impl BodyLimitProbe {
    pub(crate) fn attach(request: &mut Request) -> Self {
        let probe = Self::default();
        request.extensions_mut().insert(probe.clone());
        probe
    }

    /// limit 层按 Content-Length 短路时不调用内层，内层未到达即是 limit 层返回的 413。
    pub(crate) fn rejected(&self) -> bool {
        !self.0.passed_limit.load(Ordering::Acquire) || self.0.exceeded.load(Ordering::Acquire)
    }
}

/// 放在 limit 层内侧：记录已通过 Content-Length 检查，并观察读 body 时是否触发上限。
pub(crate) async fn observe(request: Request, next: Next) -> Response {
    let Some(probe) = request.extensions().get::<BodyLimitProbe>().cloned() else {
        return next.run(request).await;
    };
    probe.0.passed_limit.store(true, Ordering::Release);
    let request = request.map(|body| {
        // 取出内层 error 再交给 Body::new 包装，保持 axum extractor 识别 LengthLimitError 所需的包装层数。
        Body::new(body.map_err(move |error: axum::Error| -> BoxError {
            let error = error.into_inner();
            if error.is::<LengthLimitError>() {
                probe.0.exceeded.store(true, Ordering::Release);
            }
            error
        }))
    });
    next.run(request).await
}
