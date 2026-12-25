use super::AppCtx;
use crate::RequestContext;
use crate::handler::AppErr;
use crate::request::{AfterRefusal, MAX_AFTER_RESPONSE};
use futures_util::future::BoxFuture;
use std::future::Future;
use std::time::Instant;
use tracing::Instrument;

/// 一个已登记的响应后任务：host 开始执行时传入它自己的截止时刻，拿到要运行的 future。
#[doc(hidden)]
pub type AfterWork = Box<dyn FnOnce(Option<Instant>) -> BoxFuture<'static, ()> + Send>;

#[track_caller]
fn refused(refusal: AfterRefusal) -> AppErr {
    match refusal {
        AfterRefusal::Unsupported => unsupported("this context is not serving an HTTP request"),
        AfterRefusal::Produced => unsupported("the response of this request was already produced"),
        AfterRefusal::Full => AppErr::wiring(format_args!(
            "ctx.after_response accepts at most {MAX_AFTER_RESPONSE} registrations per request; run the work in one registration or submit a Task"
        ))
        .with_code("http_after_response_exceeded"),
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
        let (Some(owner), Some(request)) = (&self.after_response, &self.request) else {
            return Err(unsupported("this context is not serving an HTTP request"));
        };
        let (request, state, client_ip) = (request.clone(), self.state.clone(), self.client_ip);
        let span = tracing::Span::current();
        let work: AfterWork = Box::new(move |deadline| {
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
        });
        match owner.push_after_response(work) {
            Ok(()) => Ok(()),
            Err(refusal) => Err(refused(refusal)),
        }
    }
}

/// 请求的 context 在响应写完时已取消、期限也属于 handler；任务另起一份同 id、同安全上下文、不可取消的 context。
fn detached(
    request: &RequestContext,
    state: crate::plugin::AppState,
    deadline: Option<Instant>,
) -> RequestContext {
    request.fork_detached(state, deadline)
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
    use parking_lot::Mutex;
    use std::sync::Arc;

    async fn work(_ctx: AppCtx) -> Result<(), AppErr> {
        Ok(())
    }

    fn http_request() -> RequestContext {
        RequestContext::cancellable_since(
            "request",
            AppState::default(),
            Instant::now(),
            None,
            true,
        )
    }

    fn request_ctx(request: &RequestContext) -> AppCtx {
        let mut extensions = crate::http::Extensions::new();
        extensions.insert(request.clone());
        AppCtx::from_extensions(&extensions).expect("request context")
    }

    /// 任务拿到的 ctx 不随请求取消、期限是 host 给的那一个，request id 与完整安全上下文沿用请求。
    #[tokio::test]
    async fn the_work_gets_a_detached_context_with_its_own_deadline() {
        struct StubAuthorizer;
        impl crate::auth::Authorizer for StubAuthorizer {
            fn inspect<'a>(
                &'a self,
                _request: &'a crate::auth::AuthzRequest,
            ) -> crate::auth::BoxFuture<
                'a,
                Result<crate::auth::AuthzDecision, crate::auth::AuthzError>,
            > {
                Box::pin(async { Ok(crate::auth::AuthzDecision::allow(vec!["stub".into()], 0)) })
            }
            fn plan_filter<'a>(
                &'a self,
                _request: &'a crate::auth::FilterRequest,
            ) -> crate::auth::BoxFuture<'a, Result<crate::auth::FilterPlan, crate::auth::AuthzError>>
            {
                Box::pin(async { Ok(crate::auth::FilterPlan::AllowAll) })
            }
        }

        let request = http_request();
        let guard = GuardName::new("user").unwrap();
        let identity = Arc::new(Identity::new(guard, "aping", "session").unwrap());
        let expected_principal = crate::auth::PrincipalUid::new("Employee", "aping").unwrap();
        let expected_auth = crate::auth::AuthContext::new()
            .with_tenant("acme")
            .with_metadata("department", crate::auth::AttrValue::from("ops"));
        let expected_authorizer: Arc<dyn crate::auth::Authorizer> = Arc::new(StubAuthorizer);
        request.set_identity(identity).unwrap();
        request.set_principal(expected_principal.clone()).unwrap();
        request.set_auth_context(expected_auth).unwrap();
        request
            .set_authorizer(Arc::clone(&expected_authorizer))
            .unwrap();
        let seen = Arc::new(Mutex::new(None));
        let record = seen.clone();
        request_ctx(&request)
            .after_response(move |ctx: AppCtx| async move {
                let context = ctx.request_context().expect("request context");
                let cancelled = context
                    .cancellation()
                    .is_some_and(|token| token.is_cancelled());
                let subject = ctx.identity().map(|identity| identity.subject().to_owned());
                let id = context.request_id().to_owned();
                *record.lock() = Some((
                    ctx.deadline(),
                    cancelled,
                    subject,
                    id,
                    context.principal(),
                    context.auth_context(),
                    context.authorizer(),
                ));
                Ok(())
            })
            .unwrap();
        request.cancel();
        let deadline = Instant::now();
        let mut work = request.take_after_response();
        work.pop().expect("registered")(Some(deadline)).await;
        let (seen_deadline, cancelled, subject, id, principal, auth, authorizer) =
            seen.lock().take().expect("ran");
        assert_eq!(seen_deadline, Some(deadline));
        assert!(!cancelled);
        assert_eq!(subject.as_deref(), Some("aping"));
        assert_eq!(id, "request");
        assert_eq!(principal, Some(expected_principal));
        assert_eq!(auth.tenant.as_deref(), Some("acme"));
        assert_eq!(
            auth.metadata.get("department"),
            Some(&crate::auth::AttrValue::from("ops"))
        );
        assert!(Arc::ptr_eq(
            &authorizer.expect("authorizer"),
            &expected_authorizer
        ));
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
    fn a_request_context_that_is_not_a_business_request_refuses_registration() {
        let request = RequestContext::new("probe", AppState::default());
        assert_eq!(
            code(request_ctx(&request).after_response(work)).as_deref(),
            Some("http_after_response_unsupported")
        );
        assert!(request.take_after_response().is_empty());
    }

    #[test]
    fn a_request_takes_sixteen_registrations_until_the_response_is_produced() {
        let request = http_request();
        let ctx = request_ctx(&request);
        for _ in 0..MAX_AFTER_RESPONSE {
            ctx.after_response(work).expect("within the limit");
        }
        assert_eq!(
            code(ctx.after_response(work)).as_deref(),
            Some("http_after_response_exceeded")
        );
        assert_eq!(request.take_after_response().len(), MAX_AFTER_RESPONSE);
        assert_eq!(
            code(ctx.after_response(work)).as_deref(),
            Some("http_after_response_unsupported")
        );
    }
}
