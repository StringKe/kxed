//! Livecell 组件按名字调用 procedure 的宿主实现：身份取本页 viewer 的凭据，每次组件回调到认证存储重新核对，已撤销的会话或权限在下一次事件里返回 403；核对后的身份写入 ctx，按进程内调用走流水线。

mod coerce;
mod denied;
mod mutation;
#[cfg(feature = "livecell-fly")]
pub(crate) mod ops;
mod typed;

use coerce::Coerced;

#[cfg(feature = "livecell-fly")]
pub use denied::register_submit_rejection_hook;
pub use typed::LiveProcedures;

use crate::livecell::app_ctx::LivecellAppCtx;
use crate::livecell::into_live_error;
use crate::livecell::viewer_identity;
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr, RequestContext, StatusCode, ValidationRejection};
use kxed_livecell::{
    ComponentFuture, DeniedSubmit, LiveError, LiveResult, LiveStream, ProcedureInfo, ProcedureKind,
    ProcedureRunner, ResourceMutation, SubmitRejection, Viewer,
};
use kxed_runtime::procedure::{
    self as procedure, CallRequest, Capabilities, IdentityResolution, Origin,
    ProcedureKind as CoreKind, ProcedureRegistration, Session, WireOutput,
};
use serde_json::Value;
use std::any::Any;

/// 装进 `LivecellRuntime` 的 runner；`AppCtx` 在 `LivecellPlugin::start` 才有，之前的调用是 `Unavailable`。
pub(crate) struct HostProcedures {
    app: LivecellAppCtx,
    denied: denied::DeniedWindows,
}

impl HostProcedures {
    pub(crate) fn new(app: LivecellAppCtx) -> Self {
        Self {
            app,
            denied: denied::DeniedWindows::default(),
        }
    }

    /// `start` 之后才有；之前与没有装入宿主 runner 的 runtime 一样是 `None`。
    pub(crate) fn app_state_of(
        runtime: &kxed_livecell::LivecellRuntime,
    ) -> Option<kxed_core::plugin::AppState> {
        let runner = runtime.procedure_runner()?;
        let host = runner.as_any().downcast_ref::<Self>()?;
        Some(host.app.get()?.app_state())
    }

    /// 已登录页面的凭据失效时按无权拒绝，不退化成匿名调用；匿名页面只能调用 `public` 的 procedure。
    async fn run<T>(
        &self,
        viewer: &Viewer,
        work: impl FnOnce(Session) -> BoxFuture<'static, Result<T, AppErr>>,
    ) -> LiveResult<T> {
        self.settle(viewer, work).await?.map_err(into_live_error)
    }

    /// 外层是页面身份与应用状态的失败，内层是 procedure 自己的结果，调用方要合并字段违例时用它。
    async fn settle<T>(
        &self,
        viewer: &Viewer,
        work: impl FnOnce(Session) -> BoxFuture<'static, Result<T, AppErr>>,
    ) -> LiveResult<Result<T, AppErr>> {
        let app = self.app.require()?;
        let state = app.app_state();
        // 有认证存储却没有会话（JWT guard 的 viewer）时无从核对，按 401 拒绝，不用 viewer 字段拼身份；
        // 经 Fly 无状态 SSO Cookie 验签且未吊销的访客放行，由 `viewer_identity::resolve` 构造同源 `Identity` 透传给 `ctx.auth()`。
        let unverifiable = viewer.subject().is_some()
            && viewer.auth_session().is_none()
            && state.get::<IdentityResolution>().is_some()
            && !viewer_identity::is_verified_stateless_sso(&state, viewer).await;
        if unverifiable {
            return Err(into_live_error(AppErr::unauthorized()));
        }
        let identity = viewer_identity::resolve(&state, viewer, None)
            .await
            .map_err(into_live_error)?;
        let request_id = kxed_core::audit::current_request_id()
            .unwrap_or_else(|| "livecell-procedure".to_owned());
        let request = RequestContext::new(request_id, state);
        let merged_auth = merge_viewer_auth_context(viewer, identity.as_deref());
        match identity {
            Some(identity) => request.set_identity(identity).map_err(|_| refused())?,
            None if viewer.is_authenticated() => return Err(refused()),
            None => {}
        }
        if let Some(principal) = viewer.principal() {
            request.set_principal(principal).map_err(|_| refused())?;
        }
        request
            .set_auth_context(merged_auth)
            .map_err(|_| refused())?;
        if let Some(authorizer) = viewer.authorizer() {
            request
                .set_authorizer(std::sync::Arc::clone(authorizer))
                .map_err(|_| refused())?;
        }
        // 页面是网络上的客户端：与 `/_rpc` 同样只接受非 internal 的 procedure、执行限流与 recent_auth。
        let session = Session::open(
            AppCtx::with_request(request),
            Origin::Remote {
                client_ip: viewer.client_ip(),
            },
            None,
            Capabilities::LIVECELL,
        )
        .map_err(into_live_error)?;
        Ok(work(session).await)
    }

    /// 转换失败的字段已被移除：补零值后走一遍校验，把类型违例与 garde 违例合成同一个 422 再换成 `LiveError`。
    async fn check(
        &self,
        viewer: &Viewer,
        registration: &'static ProcedureRegistration,
        coerced: Coerced,
    ) -> LiveResult {
        let name = registration.descriptor.name;
        let Coerced {
            value,
            mut violations,
        } = coerced;
        let outcome = self
            .settle(viewer, move |session| {
                Box::pin(async move { session.validate(name, value).await })
            })
            .await?;
        if let Err(error) = outcome {
            match error.status() == StatusCode::UNPROCESSABLE_ENTITY {
                true => violations.extend(error.violations().iter().cloned()),
                false => return Err(into_live_error(error)),
            }
        }
        match violations.is_empty() {
            true => Ok(()),
            false => Err(into_live_error(AppErr::from(ValidationRejection::new(
                violations,
            )))),
        }
    }

    /// 表单字符串转成 input 的 JSON 类型；有转换失败的字段时不执行，返回与 garde 违例合并后的字段错误。
    async fn typed_input(
        &self,
        viewer: &Viewer,
        registration: &'static ProcedureRegistration,
        input: Value,
    ) -> LiveResult<Value> {
        let coerced = coerce::coerce(&(registration.descriptor.input)(), input);
        if coerced.violations.is_empty() {
            return Ok(coerced.value);
        }
        match self.check(viewer, registration, coerced).await {
            Err(error) => Err(error),
            Ok(()) => Err(LiveError::internal("type violations were dropped")),
        }
    }
}

fn merge_viewer_auth_context(
    viewer: &Viewer,
    identity: Option<&kxed_core::Identity>,
) -> kxed_core::auth::AuthContext {
    let mut auth_context = viewer.auth_context();
    if let Some(identity) = identity {
        auth_context.fill_missing_from(kxed_core::auth::AuthContext::from_identity(identity));
    }
    auth_context
}

fn refused() -> LiveError {
    LiveError::forbidden("You do not have permission to do this.")
}

fn registration(name: &str) -> LiveResult<&'static ProcedureRegistration> {
    procedure::find(name).ok_or_else(|| LiveError::not_found("The operation does not exist."))
}

impl ProcedureRunner for HostProcedures {
    fn call<'a>(
        &'a self,
        viewer: &'a Viewer,
        name: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult<Value>> {
        Box::pin(async move {
            let registration = registration(name)?;
            if registration.descriptor.stream {
                return Err(LiveError::internal(format!(
                    "procedure `{name}` streams; subscribe to it instead of calling it"
                )));
            }
            let input = self.typed_input(viewer, registration, input).await?;
            match self
                .run(viewer, move |session| {
                    Box::pin(async move {
                        session
                            .call(CallRequest::new(registration.descriptor.name, input))
                            .await
                    })
                })
                .await?
            {
                WireOutput::Value(value) => Ok(value),
                WireOutput::Stream(_) => Err(LiveError::internal(format!(
                    "procedure `{name}` returned a stream"
                ))),
            }
        })
    }

    fn admit_many<'a>(
        &'a self,
        viewer: &'a Viewer,
        name: &'a str,
        keys: Vec<Value>,
    ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
        Box::pin(async move {
            let registration = registration(name)?;
            let name = registration.descriptor.name;
            let schema = (registration.descriptor.input)();
            // 行 key 在 wire 上是字符串，按 input 里 `id` 的类型转换后再交给绑定。
            let keys = keys
                .into_iter()
                .map(|key| {
                    let mut coerced =
                        coerce::coerce(&schema, serde_json::json!({ "id": key.clone() }));
                    match coerced.violations.is_empty() {
                        true => coerced.value.get_mut("id").map(Value::take).unwrap_or(key),
                        false => key,
                    }
                })
                .collect();
            self.run(viewer, move |session| {
                Box::pin(async move { session.admit_many(name, keys).await })
            })
            .await
        })
    }

    fn validate<'a>(
        &'a self,
        viewer: &'a Viewer,
        name: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult> {
        Box::pin(async move {
            let registration = registration(name)?;
            let coerced = coerce::coerce(&(registration.descriptor.input)(), input);
            self.check(viewer, registration, coerced).await
        })
    }

    /// 元素的 `AppErr` 按 `call` 同样换成 `LiveError`；授权复查与背压由 `kxed-runtime::procedure` 的流水线负责。
    fn stream<'a>(
        &'a self,
        viewer: &'a Viewer,
        name: &'a str,
        input: Value,
    ) -> ComponentFuture<'a, LiveResult<LiveStream>> {
        Box::pin(async move {
            let registration = registration(name)?;
            if !registration.descriptor.stream {
                return Err(LiveError::internal(format!(
                    "procedure `{name}` does not stream; call it instead"
                )));
            }
            let input = self.typed_input(viewer, registration, input).await?;
            match self
                .run(viewer, move |session| {
                    Box::pin(async move {
                        session
                            .call(CallRequest::new(registration.descriptor.name, input))
                            .await
                    })
                })
                .await?
            {
                WireOutput::Stream(stream) => Ok(Box::pin(
                    stream.map(|item| item.map(|item| item.value).map_err(into_live_error)),
                ) as LiveStream),
                WireOutput::Value(_) => Err(LiveError::internal(format!(
                    "procedure `{name}` returned a single value"
                ))),
            }
        })
    }

    fn describe(&self, name: &str) -> Option<ProcedureInfo> {
        let descriptor = procedure::find(name)?.descriptor;
        let kind = match descriptor.kind {
            CoreKind::Query => ProcedureKind::Query,
            CoreKind::Mutation => ProcedureKind::Mutation,
            CoreKind::Subscription => ProcedureKind::Subscription,
        };
        Some(ProcedureInfo::new(kind, descriptor.stream, descriptor.bind))
    }

    fn denied<'a>(&'a self, viewer: &'a Viewer, submit: DeniedSubmit) -> ComponentFuture<'a, ()> {
        Box::pin(async move {
            // start 之前没有页面能提交，这里取不到 AppCtx 只会出现在测试替身里。
            if let Some(app) = self.app.get() {
                denied::record(&app, &self.denied, viewer, submit).await;
            }
        })
    }

    fn submit_rejected<'a>(
        &'a self,
        viewer: &'a Viewer,
        rejection: SubmitRejection,
    ) -> ComponentFuture<'a, ()> {
        Box::pin(async move {
            if let Some(app) = self.app.get() {
                denied::notify_hook(&app, viewer, rejection).await;
            }
        })
    }

    fn resource_mutated<'a>(
        &'a self,
        viewer: &'a Viewer,
        mutation: ResourceMutation,
    ) -> ComponentFuture<'a, ()> {
        Box::pin(async move {
            if let Some(app) = self.app.get() {
                mutation::record(&app, viewer, mutation).await;
            }
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(all(test, feature = "livecell-sdui"))]
mod rule_parity;
#[cfg(test)]
mod tests;
