use super::auth::caller::Source;
use super::auth::gate::{admit, credential_identity, expose, Admitted};
use super::placement::{call_remote, forwarded};
use super::recheck::{rechecked, Recheck};
use super::{
    upload, Caller, OutputShape, Procedure, ProcedureDescriptor, ProcedureKind, UploadService,
    WireOutput,
};
use futures_util::future::BoxFuture;
use kxed_core::__private::input_violations;
use kxed_core::{AppCtx, AppErr, StatusCode};
use serde_json::Value;
use std::any::TypeId;
use std::sync::Arc;

/// 每次调用唯一的流水线：身份、暴露、role 与 permission、入口层、input 校验与上传令牌、记录绑定、`can`、函数体。
/// 进程内的 [`crate::procedure::AppCtxProcedures::call`] 与各宿主 adapter 都经过这里，同一调用得到同一个结果与同一个 `AppErr`。
#[doc(hidden)]
pub async fn execute<P: Procedure>(
    ctx: &AppCtx,
    caller: Caller,
    input: P::Input,
) -> Result<P::Output, AppErr> {
    let started = std::time::Instant::now();
    let labels = super::metrics::Labels::of(&caller);
    let result = async {
        if let Some(remote) = remote_for::<P>(ctx, &caller).await? {
            return call_remote::<P>(remote.as_ref(), &input).await;
        }
        run::<P>(ctx, caller, input).await.map(|(_, output)| output)
    }
    .await;
    record(P::descriptor(), labels, started, result.as_ref().err());
    result
}

fn record(
    descriptor: &ProcedureDescriptor,
    labels: super::metrics::Labels,
    started: std::time::Instant,
    error: Option<&AppErr>,
) {
    super::metrics::call(descriptor.name, labels, error);
    if kxed_core::debug_trace::is_recording() {
        let err_code = error.map(|e| e.code().unwrap_or("error"));
        crate::business_trace::record_procedure(
            descriptor.name,
            descriptor.kind.as_str(),
            labels.transport(),
            started,
            err_code,
        );
    }
}

/// `internal` 的 procedure 不挂 `/_rpc`，放置恒为本机；对外传输借用本机保管的远程凭据前必须已在本机建立认证身份。
async fn remote_for<P: Procedure>(
    ctx: &AppCtx,
    caller: &Caller,
) -> Result<Option<std::sync::Arc<dyn super::RemoteProcedures>>, AppErr> {
    let descriptor = P::descriptor();
    if descriptor.internal {
        return Ok(None);
    }
    let Some(remote) = forwarded(ctx, descriptor.name) else {
        return Ok(None);
    };
    authorize_remote(ctx, caller, descriptor).await?;
    Ok(Some(remote))
}

async fn authorize_remote(
    ctx: &AppCtx,
    caller: &Caller,
    descriptor: &'static ProcedureDescriptor,
) -> Result<(), AppErr> {
    if caller.is_external() {
        expose(caller, descriptor)?;
        let authenticated = match &caller.0 {
            Source::Ambient(_) => ctx.identity().is_some(),
            Source::Credential(_, credential) => credential_identity(ctx, credential, descriptor)
                .await?
                .is_some(),
            _ => true,
        };
        if !authenticated {
            return Err(AppErr::unauthorized());
        }
    }
    Ok(())
}

async fn run<P: Procedure>(
    ctx: &AppCtx,
    caller: Caller,
    input: P::Input,
) -> Result<(Admitted, P::Output), AppErr> {
    let admitted = admit(ctx, &caller, P::descriptor()).await?;
    run_admitted::<P>(admitted, caller, input).await
}

async fn run_admitted<P: Procedure>(
    admitted: Admitted,
    caller: Caller,
    input: P::Input,
) -> Result<(Admitted, P::Output), AppErr> {
    let governance = caller.effective_governance();
    check_input(&admitted, &input).await?;
    let invoke = P::invoke(&admitted.scope, input, admitted.checks);
    let governed = super::governance::within_governance(governance, invoke);
    let output =
        super::auth::delegate::with_idempotency(caller.1.idempotency_key, governed).await?;
    Ok((admitted, output))
}

async fn check_input(admitted: &Admitted, input: &impl InputCheck) -> Result<(), AppErr> {
    input.violations()?;
    let tokens = upload::tokens_in(input)?;
    if tokens.is_empty() {
        return Ok(());
    }
    let service = admitted
        .scope
        .state::<Arc<dyn UploadService>>()
        .ok_or_else(upload::not_registered)?;
    let who = admitted.who.as_deref().ok_or_else(upload::invalid)?;
    if tokens.iter().all(|token| service.accepts(token, who)) {
        Ok(())
    } else {
        Err(upload::invalid())
    }
}

trait InputCheck: serde::Serialize {
    fn violations(&self) -> Result<(), AppErr>;
}

impl<T: serde::Serialize + garde::Validate<Context = ()>> InputCheck for T {
    fn violations(&self) -> Result<(), AppErr> {
        input_violations(self)
    }
}

/// 对外入口的形态：JSON 解码成 input，再走 [`execute`]。无 input 的 procedure 接受缺省、`null` 与 `{}`。
#[doc(hidden)]
pub fn json_call<P: Procedure>(
    ctx: AppCtx,
    caller: Caller,
    input: Value,
) -> BoxFuture<'static, Result<WireOutput, AppErr>> {
    measured_wire(
        P::descriptor(),
        super::metrics::Labels::of(&caller),
        wire_call::<P>(ctx, caller, input),
    )
}

#[cfg(feature = "procedure-client")]
pub(super) fn forward_subscription<'a>(
    ctx: &'a AppCtx,
    caller: &'a Caller,
    descriptor: &'static ProcedureDescriptor,
    router: Arc<super::RpcRouter>,
    request: super::CallRequest,
) -> BoxFuture<'a, Result<WireOutput, AppErr>> {
    measured_wire(descriptor, super::metrics::Labels::of(caller), async move {
        authorize_remote(ctx, caller, descriptor).await?;
        router.subscribe(descriptor, request).await
    })
}

fn measured_wire<'a>(
    descriptor: &'static ProcedureDescriptor,
    labels: super::metrics::Labels,
    call: impl std::future::Future<Output = Result<WireOutput, AppErr>> + Send + 'a,
) -> BoxFuture<'a, Result<WireOutput, AppErr>> {
    Box::pin(async move {
        let started = std::time::Instant::now();
        let result = call.await;
        record(descriptor, labels, started, result.as_ref().err());
        match result {
            Ok(WireOutput::Stream(stream)) => Ok(WireOutput::Stream(super::metrics::frames(
                stream,
                descriptor.name,
                labels,
            ))),
            other => other,
        }
    })
}

async fn wire_call<P: Procedure>(
    ctx: AppCtx,
    caller: Caller,
    input: Value,
) -> Result<WireOutput, AppErr> {
    let descriptor = P::descriptor();
    if let Some(remote) = remote_for::<P>(&ctx, &caller).await? {
        return remote.call(descriptor.name, input).await;
    }
    let admitted = admit(&ctx, &caller, descriptor).await?;
    let key = descriptor.bind.then(|| input.get("id").cloned()).flatten();
    let input = decode::<P::Input>(input)?;
    let (admitted, output) = run_admitted::<P>(admitted, caller, input).await?;
    let wire = output.into_wire(descriptor.kind)?;
    let WireOutput::Stream(stream) = wire else {
        return Ok(wire);
    };
    let guarded = admitted.checks.policy && descriptor.kind != ProcedureKind::Mutation;
    if !guarded {
        return Ok(WireOutput::Stream(stream));
    }
    let registration = super::registry::find_raw(descriptor.name).ok_or_else(AppErr::not_found)?;
    let recheck = Recheck {
        ctx,
        who: admitted.who,
        key,
        registration,
    };
    Ok(WireOutput::Stream(rechecked(stream, recheck)))
}

pub(super) fn decode<T: serde::de::DeserializeOwned + 'static>(input: Value) -> Result<T, AppErr> {
    let unit = TypeId::of::<T>() == TypeId::of::<()>();
    let input = match input {
        Value::Object(fields) if unit && fields.is_empty() => Value::Null,
        other => other,
    };
    serde_json::from_value(input).map_err(|error| {
        AppErr::new(StatusCode::BAD_REQUEST, error.to_string()).with_code("invalid_json")
    })
}
