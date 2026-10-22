use super::AppCtx;
use crate::handler::AppErr;
use crate::RequestContext;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use std::future::Future;
use std::sync::Arc;
use std::time::Instant;
use tracing::Instrument;

const MAX_AFTER_RESPONSE: usize = 16;

/// 一个已登记的响应后任务：host 开始执行时传入它自己的截止时刻，拿到要运行的 future。
#[doc(hidden)]
pub type AfterWork = Box<dyn FnOnce(Option<Instant>) -> BoxFuture<'static, ()> + Send>;

/// host 在准入时放进请求扩展的响应后任务队列；响应产生时 host 取走全部任务，之后的登记返回错误。
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct AfterResponse(Arc<Mutex<Queue>>);

#[derive(Default)]
struct Queue {
    taken: bool,
    work: Vec<AfterWork>,
}

impl AfterResponse {
    pub fn new() -> Self {
        Self::default()
    }

    /// 响应产生时调用：关闭登记并按登记顺序返回任务，5xx 响应由 host 丢弃它们而不执行。
    pub fn take(&self) -> Vec<AfterWork> {
        let mut queue = self.0.lock();
        queue.taken = true;
        std::mem::take(&mut queue.work)
    }

    #[track_caller]
    fn push(&self, work: AfterWork) -> Result<(), AppErr> {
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
    /// 响应写完后在本进程按登记顺序调用 `work(ctx)`，停机时纳入 HTTP drain 等待；5xx 响应不执行，进程崩溃会丢失，要持久执行用 Task。
    /// `ctx` 沿用本请求的 request id 与身份，不随请求结束取消，期限从开始执行起算 `server.http.handler_timeout`。
    /// 每个请求至多 16 个，超出返回 500 `http_after_response_exceeded`；不在 HTTP 请求里或响应已产生时返回 500 `http_after_response_unsupported`。
    #[track_caller]
    pub fn after_response<F, Fut>(&self, work: F) -> Result<(), AppErr>
    where
        F: FnOnce(AppCtx) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        let (Some(queue), Some(request)) = (&self.after_response, &self.request) else {
            return Err(unsupported("this context is not serving an HTTP request"));
        };
        let (request, state, client_ip) = (request.clone(), self.state.clone(), self.client_ip);
        let span = tracing::Span::current();
        queue.push(Box::new(move |deadline| {
            let detached = detached(&request, state, deadline);
            let mut ctx = AppCtx::with_request(detached.clone());
            ctx.client_ip = client_ip;
            let reported = async move {
                if let Err(error) = work(ctx).await {
                    tracing::warn!(
                        category = "http",
                        status = error.status().as_u16(),
                        code = error.code().unwrap_or("none"),
                        "work registered with ctx.after_response failed"
                    );
                }
            };
            Box::pin(crate::audit::within_request(
                detached,
                reported.instrument(span),
            ))
        }))
    }
}

/// 请求的 context 在响应写完时已取消、期限也属于 handler；任务另起一份同 id、同身份、不可取消的 context。
fn detached(
    request: &RequestContext,
    state: crate::plugin::AppState,
    deadline: Option<Instant>,
) -> RequestContext {
    let detached = RequestContext::with_options(request.request_id(), state, deadline, None);
    if let Some(identities) = request.identities() {
        detached
            .set_identities(identities.clone())
            .expect("a fresh request context has no identities yet");
    }
    detached
}

#[track_caller]
fn unsupported(reason: &str) -> AppErr {
    AppErr::wiring(format_args!(
        "ctx.after_response is unavailable: {reason}; register it in the HTTP handler before returning, or submit a Task"
    ))
    .with_code("http_after_response_unsupported")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::AppState;
    use crate::{GuardName, Identity};

    async fn work(_ctx: AppCtx) -> Result<(), AppErr> {
        Ok(())
    }

    fn request_ctx(queue: &AfterResponse, request: RequestContext) -> AppCtx {
        let mut extensions = axum::http::Extensions::new();
        extensions.insert(queue.clone());
        extensions.insert(request);
        AppCtx::from_extensions(&extensions).expect("request context")
    }

    /// 任务拿到的 ctx 不随请求取消、期限是 host 给的那一个，request id 与身份沿用请求。
    #[tokio::test]
    async fn the_work_gets_a_detached_context_with_its_own_deadline() {
        let request = RequestContext::cancellable("request", AppState::default());
        let guard = GuardName::new("user").unwrap();
        let identity = Arc::new(Identity::new(guard, "subject", "session").unwrap());
        request.set_identity(identity).unwrap();
        let queue = AfterResponse::new();
        let seen = Arc::new(Mutex::new(None));
        let record = seen.clone();
        request_ctx(&queue, request.clone())
            .after_response(move |ctx: AppCtx| async move {
                let context = ctx.request_context().expect("request context");
                let cancelled = context
                    .cancellation()
                    .is_some_and(|token| token.is_cancelled());
                let subject = ctx.identity().map(|identity| identity.subject().to_owned());
                let id = context.request_id().to_owned();
                *record.lock() = Some((ctx.deadline(), cancelled, subject, id));
                Ok(())
            })
            .unwrap();
        request.cancel();
        let deadline = Instant::now();
        let mut work = queue.take();
        work.pop().expect("registered")(Some(deadline)).await;
        let (seen_deadline, cancelled, subject, id) = seen.lock().take().expect("ran");
        assert_eq!(seen_deadline, Some(deadline));
        assert!(!cancelled);
        assert_eq!(subject.as_deref(), Some("subject"));
        assert_eq!(id, "request");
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
            code(ctx.after_response(|_ctx| async { Ok(()) })).as_deref(),
            Some("http_after_response_unsupported")
        );
    }

    #[test]
    fn a_request_takes_sixteen_registrations_until_the_response_is_produced() {
        let queue = AfterResponse::new();
        let ctx = request_ctx(&queue, RequestContext::new("request", AppState::default()));
        for _ in 0..MAX_AFTER_RESPONSE {
            ctx.after_response(work).expect("within the limit");
        }
        assert_eq!(
            code(ctx.after_response(work)).as_deref(),
            Some("http_after_response_exceeded")
        );
        assert_eq!(queue.take().len(), MAX_AFTER_RESPONSE);
        assert_eq!(
            code(ctx.after_response(work)).as_deref(),
            Some("http_after_response_unsupported")
        );
    }
}
