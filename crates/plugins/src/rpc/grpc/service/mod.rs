//! gRPC 线协议：请求是 5 字节头加 protobuf，响应同格式并以 trailers 结束；消息按 descriptor 动态编解码。

mod codec;
mod frame;

use self::codec::{decode_input, encode};
use self::frame::{error_trailers, ok_trailers, unframe, write_error_headers};
use crate::rpc::grpc::events::{
    GrpcEvent, GrpcEventOutcome, emit_grpc_event, outcome_from_app_err,
};
use crate::rpc::grpc::status::grpc_code_of;
use crate::rpc::grpc::{GrpcState, Method};
use bytes::Bytes;
use futures_util::stream::{BoxStream, StreamExt};
use http_body::Frame;
use http_body_util::StreamBody;
use kxed_core::http::extract::{Extension, Path, State};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{Body, HeaderMap, HeaderValue, Response, StatusCode, Uri, header};
use kxed_core::{
    AllowedOrigins, AppCtx, AppErr, IdempotencyKeyHeader, RequestScheme, TrustedForwardedHost,
    accepts_with_trusted_host,
};
use kxed_runtime::procedure::{
    BearerResolution, CONFIRMATION_HEADER, CallMeta, CallRequest, Capabilities, Credential, Origin,
    Session, WireItem, WireOutput,
};
use serde_json::Value;
use std::convert::Infallible;
use std::sync::Arc;

#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle(
    State(state): State<Arc<GrpcState>>,
    Path(method): Path<String>,
    uri: Uri,
    scheme: RequestScheme,
    trusted_host: Option<Extension<TrustedForwardedHost>>,
    headers: HeaderMap,
    ctx: AppCtx,
    body: Bytes,
) -> Response {
    if !is_grpc_content(&headers) {
        return AppErr::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "gRPC endpoints take application/grpc",
        )
        .with_code("unsupported_media_type")
        .into_response();
    }
    let req_id = ctx.request_context().map(|req| req.request_id().to_owned());
    let fail = |procedure: Option<&str>,
                subject: Option<String>,
                tenant: Option<String>,
                error: AppErr| {
        emit_err(
            &state,
            &method,
            procedure,
            subject,
            tenant,
            req_id.clone(),
            &error,
        );
        error_response(error)
    };
    let trusted_host = trusted_host.as_ref().map(|Extension(host)| host);
    if let Err(error) = check_cookie_origin(&ctx, &headers, &uri, scheme, trusted_host) {
        return fail(None, None, None, error);
    }
    let api_version = CallMeta::api_version_from_headers(&headers);
    let Some(method_desc) = state.methods.get(&method) else {
        let error = Session::check_api_version(&ctx, api_version)
            .err()
            .unwrap_or_else(|| AppErr::new(StatusCode::NOT_FOUND, "no such gRPC method"));
        return fail(None, None, None, error);
    };
    let procedure_name = method_desc.procedure;
    if let Err(error) = Session::check_api_version(&ctx, api_version) {
        return fail(Some(procedure_name), None, None, error);
    }
    let credential = match credential(&ctx, &headers).await {
        Ok(credential) => credential,
        Err(error) => return fail(Some(procedure_name), None, None, error),
    };
    let subject = credential
        .as_ref()
        .map(|c| c.subject.to_string())
        .or_else(|| ctx.identity().map(|id| id.subject().to_owned()));
    let tenant = credential
        .as_ref()
        .and_then(|c| c.tenant.as_deref().map(str::to_owned))
        .or_else(|| ctx.identity().and_then(|id| id.tenant().map(str::to_owned)));
    let payload = match unframe(&body) {
        Ok(payload) => payload,
        Err(error) => return fail(Some(procedure_name), subject, tenant, error),
    };
    let client_ip = ctx.client_ip();
    let session = match Session::open(
        ctx.clone(),
        Origin::Remote { client_ip },
        credential,
        Capabilities::GRPC,
    ) {
        Ok(session) => session,
        Err(error) => return fail(Some(procedure_name), subject, tenant, error),
    };
    let idempotency_key = match IdempotencyKeyHeader::client_key(&headers) {
        Ok(key) => key.map(Into::into),
        Err(error) => return fail(Some(procedure_name), subject, tenant, error),
    };
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let meta = CallMeta {
        idempotency_key,
        api_version,
        confirmation: text(CONFIRMATION_HEADER).map(Into::into),
        transport: "grpc",
    };
    let input = match decode_input(method_desc, &payload, &state.omittable_repeated) {
        Ok(input) => input,
        Err(decode_error) => {
            let request = CallRequest::new(procedure_name.to_owned(), Value::Null).with_meta(meta);
            let error = session.reject_decode_error(request, decode_error).await;
            return fail(Some(procedure_name), subject, tenant, error);
        }
    };
    let request = CallRequest::new(procedure_name.to_owned(), input).with_meta(meta);
    match session.call(request).await {
        Ok(output) => {
            emit_grpc_event(
                state.event_hook.as_ref(),
                GrpcEvent {
                    method,
                    procedure: Some(procedure_name.to_owned()),
                    subject,
                    tenant,
                    request_id: req_id,
                    outcome: GrpcEventOutcome::Allowed,
                    grpc_code: 0,
                    error_code: None,
                },
            );
            match output {
                WireOutput::Value(value) => unary(method_desc, value),
                WireOutput::Stream(stream) => streaming(method_desc, stream),
            }
        }
        Err(error) => fail(Some(procedure_name), subject, tenant, error),
    }
}

fn emit_err(
    state: &GrpcState,
    method: &str,
    procedure: Option<&str>,
    subject: Option<String>,
    tenant: Option<String>,
    request_id: Option<String>,
    error: &AppErr,
) {
    emit_grpc_event(
        state.event_hook.as_ref(),
        GrpcEvent {
            method: method.to_owned(),
            procedure: procedure.map(str::to_owned),
            subject,
            tenant,
            request_id,
            outcome: outcome_from_app_err(error),
            grpc_code: grpc_code_of(error),
            error_code: error.code().map(str::to_owned),
        },
    );
}

/// `authorization: Bearer <token>` 经 `BearerResolution` 换成会话凭据；没有头时按匿名调用。
async fn credential(ctx: &AppCtx, headers: &HeaderMap) -> Result<Option<Credential>, AppErr> {
    if ctx.identity().is_some() {
        return Ok(None);
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            let (scheme, token) = value.split_once(' ')?;
            scheme
                .eq_ignore_ascii_case("Bearer")
                .then_some(token.trim())
        })
        .filter(|token| !token.is_empty());
    let Some(token) = token else {
        return Ok(None);
    };
    let Some(resolution) = ctx.state::<BearerResolution>() else {
        return Err(AppErr::wiring(
            "a gRPC bearer needs AuthPlugin; register it to accept credentials",
        ));
    };
    let identity = resolution.resolve(Arc::from(token)).await?;
    Ok(Some(Credential {
        guard: identity.guard().clone(),
        auth_session: Arc::from(identity.auth_session().unwrap_or(identity.subject())),
        subject: Arc::from(identity.subject()),
        tenant: identity.tenant().map(Arc::from),
    }))
}

fn unary(method: &Method, value: Value) -> Response {
    let payload = match encode(&method.output, &value, method.wrap_output) {
        Ok(payload) => payload,
        Err(error) => return error_response(error),
    };
    let body = StreamBody::new(futures_util::stream::iter(vec![
        Ok::<_, Infallible>(Frame::data(payload)),
        Ok(Frame::trailers(ok_trailers())),
    ]));
    response(Body::new(body), "application/grpc+proto")
}

fn streaming(method: &Method, stream: BoxStream<'static, Result<WireItem, AppErr>>) -> Response {
    let output = method.output.clone();
    let wrap = method.wrap_output;
    let body = StreamBody::new(futures_util::stream::unfold(
        (stream, output, wrap, false),
        |(mut stream, output, wrap, done)| async move {
            if done {
                return None;
            }
            match stream.next().await {
                Some(Ok(item)) => match encode(&output, &item.value, wrap) {
                    Ok(bytes) => Some((
                        Ok::<_, Infallible>(Frame::data(bytes)),
                        (stream, output, wrap, false),
                    )),
                    Err(error) => Some((
                        Ok(Frame::trailers(error_trailers(&error))),
                        (stream, output, wrap, true),
                    )),
                },
                Some(Err(error)) => Some((
                    Ok(Frame::trailers(error_trailers(&error))),
                    (stream, output, wrap, true),
                )),
                None => Some((
                    Ok(Frame::trailers(ok_trailers())),
                    (stream, output, wrap, true),
                )),
            }
        },
    ));
    response(Body::new(body), "application/grpc+proto")
}

fn response(body: Body, content_type: &'static str) -> Response {
    let mut response = Response::new(body);
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert("grpc-encoding", HeaderValue::from_static("identity"));
    response
}

fn error_response(error: AppErr) -> Response {
    let mut response = Response::new(Body::empty());
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/grpc"),
    );
    write_error_headers(headers, &error);
    response
}

fn is_grpc_content(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| {
            let media = media.trim();
            media.eq_ignore_ascii_case("application/grpc")
                || media
                    .get(..17)
                    .is_some_and(|p| p.eq_ignore_ascii_case("application/grpc+"))
        })
}

fn check_cookie_origin(
    ctx: &AppCtx,
    headers: &HeaderMap,
    uri: &Uri,
    scheme: RequestScheme,
    trusted_host: Option<&TrustedForwardedHost>,
) -> Result<(), AppErr> {
    if !ctx
        .identity()
        .is_some_and(|identity| identity.is_cookie_session())
    {
        return Ok(());
    }
    let allowed = ctx.state::<AllowedOrigins>().unwrap_or_default();
    if accepts_with_trusted_host(headers, uri, allowed.as_slice(), Some(scheme), trusted_host) {
        return Ok(());
    }
    Err(AppErr::new(
        StatusCode::FORBIDDEN,
        "cross-site requests to a gRPC endpoint are refused; send from the app's own origin or use a Bearer token",
    )
    .with_code("rpc_cross_site_denied"))
}
