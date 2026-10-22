use super::AppCtx;
use crate::handler::AppErr;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use std::future::Future;
use std::sync::Arc;
use tracing::Instrument;

const MAX_AFTER_RESPONSE: usize = 16;

/// host 在准入时放进请求扩展的响应后任务队列；响应产生时 host 取走全部任务，之后的登记返回错误。
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct AfterResponse(Arc<Mutex<Queue>>);

#[derive(Default)]
struct Queue {
    taken: bool,
    work: Vec<BoxFuture<'static, ()>>,
}

impl AfterResponse {
    pub fn new() -> Self {
        Self::default()
    }

    /// 响应产生时调用：关闭登记并按登记顺序返回任务，5xx 响应由 host 丢弃它们而不执行。
    pub fn take(&self) -> Vec<BoxFuture<'static, ()>> {
        let mut queue = self.0.lock();
        queue.taken = true;
        std::mem::take(&mut queue.work)
    }

    #[track_caller]
    fn push(&self, work: BoxFuture<'static, ()>) -> Result<(), AppErr> {
        let mut queue = self.0.lock();
        if queue.taken {
            return Err(unsupported(
                "the response of this request was already produced",
            ));
        }
        if queue.work.len() >= MAX_AFTER_RESPONSE {
            return Err(AppErr::wiring(format_args!(
                "ctx.after_response accepts at most {MAX_AFTER_RESPONSE} registrations per request; run the work in one registration or submit a Task"
            ))
            .with_code("http_after_response_exceeded"));
        }
        queue.work.push(work);
        Ok(())
    }
}

impl AppCtx {
    /// 响应写完后在本进程按登记顺序执行 `work`，停机时纳入 HTTP drain 等待；5xx 响应不执行，进程崩溃会丢失，要持久执行用 Task。
    /// 每个请求至多 16 个，超出返回 500 `http_after_response_exceeded`；不在 HTTP 请求里或响应已产生时返回 500 `http_after_response_unsupported`。
    #[track_caller]
    pub fn after_response<F>(&self, work: F) -> Result<(), AppErr>
    where
        F: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        let Some(queue) = &self.after_response else {
            return Err(unsupported("this context is not serving an HTTP request"));
        };
        let reported = async move {
            if let Err(error) = work.await {
                tracing::warn!(
                    category = "http",
                    status = error.status().as_u16(),
                    code = error.code().unwrap_or("none"),
                    "work registered with ctx.after_response failed"
                );
            }
        };
        let traced = reported.instrument(tracing::Span::current());
        let work: BoxFuture<'static, ()> = match self.request.clone() {
            Some(request) => Box::pin(crate::audit::within_request(request, traced)),
            None => Box::pin(traced),
        };
        queue.push(work)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::AppState;
    use crate::RequestContext;

    fn work() -> impl Future<Output = Result<(), AppErr>> + Send + 'static {
        async { Ok(()) }
    }

    fn code(result: Result<(), AppErr>) -> Option<String> {
        result
            .err()
            .and_then(|error| error.code().map(str::to_owned))
    }

    #[test]
    fn a_context_without_an_http_request_refuses_registration() {
        let ctx = AppCtx::new(AppState::default());
        assert_eq!(
            code(ctx.after_response(async { Ok(()) })).as_deref(),
            Some("http_after_response_unsupported")
        );
    }

    #[test]
    fn a_request_takes_sixteen_registrations_until_the_response_is_produced() {
        let queue = AfterResponse::new();
        let mut extensions = axum::http::Extensions::new();
        extensions.insert(queue.clone());
        extensions.insert(RequestContext::new("request", AppState::default()));
        let ctx = AppCtx::from_extensions(&extensions).expect("request context");
        for _ in 0..MAX_AFTER_RESPONSE {
            ctx.after_response(work()).expect("within the limit");
        }
        assert_eq!(
            code(ctx.after_response(work())).as_deref(),
            Some("http_after_response_exceeded")
        );
        assert_eq!(queue.take().len(), MAX_AFTER_RESPONSE);
        assert_eq!(
            code(ctx.after_response(work())).as_deref(),
            Some("http_after_response_unsupported")
        );
    }
}

#[track_caller]
fn unsupported(reason: &str) -> AppErr {
    AppErr::wiring(format_args!(
        "ctx.after_response is unavailable: {reason}; register it in the HTTP handler before returning, or submit a Task"
    ))
    .with_code("http_after_response_unsupported")
}
