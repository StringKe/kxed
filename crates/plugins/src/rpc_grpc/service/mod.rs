//! gRPC 线协议：请求是 5 字节头加 protobuf，响应同格式并以 trailers 结束；消息按 descriptor 动态编解码。

mod frame;

use self::frame::{envelope, error_trailers, ok_trailers, unframe, write_error_headers};
use crate::rpc_grpc::{GrpcState, Method};
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::stream::{BoxStream, StreamExt};
use http_body::Frame;
use http_body_util::StreamBody;
use kxed_core::{
    accepts_with_scheme, AllowedOrigins, AppCtx, AppErr, IdempotencyKeyHeader, RequestScheme,
};
use kxed_runtime::procedure::{
    BearerResolution, CallMeta, CallRequest, Capabilities, Credential, Origin, Session, WireItem,
    WireOutput, CONFIRMATION_HEADER,
};
use prost::Message;
use prost_reflect::{DynamicMessage, MessageDescriptor};
use serde_json::Value;
use std::convert::Infallible;
use std::sync::Arc;

pub(crate) async fn handle(
    State(state): State<Arc<GrpcState>>,
    Path(method): Path<String>,
    uri: Uri,
    scheme: RequestScheme,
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
    if let Err(error) = check_cookie_origin(&ctx, &headers, &uri, scheme) {
        return error_response(error);
    }
    let api_version = CallMeta::api_version_from_headers(&headers);
    let Some(method) = state.methods.get(&method) else {
        let error = Session::check_api_version(&ctx, api_version)
            .err()
            .unwrap_or_else(|| AppErr::new(StatusCode::NOT_FOUND, "no such gRPC method"));
        return error_response(error);
    };
    let payload = match unframe(&body) {
        Ok(payload) => payload,
        Err(error) => return error_response(error),
    };
    let mut input = match DynamicMessage::decode(method.input.clone(), payload.as_ref()) {
        Ok(message) => match serde_json::to_value(&message) {
            Ok(value) => value,
            Err(error) => {
                return error_response(AppErr::bad_request(format!(
                    "the gRPC payload cannot be read as JSON: {error}"
                )));
            }
        },
        Err(error) => {
            return error_response(AppErr::bad_request(format!(
                "the gRPC payload does not match `{}`: {error}",
                method.input.full_name()
            )));
        }
    };
    if method.wrap_input {
        input = input.get("value").cloned().unwrap_or(Value::Null);
    }
    let credential = match credential(&ctx, &headers).await {
        Ok(credential) => credential,
        Err(error) => return error_response(error),
    };
    let idempotency_key = match IdempotencyKeyHeader::client_key(&headers) {
        Ok(key) => key.map(Into::into),
        Err(error) => return error_response(error),
    };
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let client_ip = ctx.client_ip();
    let session = match Session::open(
        ctx.clone(),
        Origin::Remote { client_ip },
        credential,
        Capabilities::GRPC,
    ) {
        Ok(session) => session,
        Err(error) => return error_response(error),
    };
    let request = CallRequest::new(method.procedure.to_owned(), input).with_meta(CallMeta {
        idempotency_key,
        api_version,
        confirmation: text(CONFIRMATION_HEADER).map(Into::into),
        transport: "grpc",
    });
    match session.call(request).await {
        Ok(WireOutput::Value(value)) => unary(method, value),
        Ok(WireOutput::Stream(stream)) => streaming(method, stream),
        Err(error) => error_response(error),
    }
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

fn encode(descriptor: &MessageDescriptor, value: &Value, wrap: bool) -> Result<Bytes, AppErr> {
    let value = if wrap {
        serde_json::json!({ "value": value.clone() })
    } else {
        value.clone()
    };
    let message = DynamicMessage::deserialize(descriptor.clone(), value).map_err(|error| {
        AppErr::internal(format!(
            "the procedure value is not a valid message: {error}"
        ))
    })?;
    let mut payload = Vec::new();
    message
        .encode(&mut payload)
        .map_err(|error| AppErr::internal(format!("the message cannot be encoded: {error}")))?;
    Ok(envelope(&payload))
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
) -> Result<(), AppErr> {
    if !ctx
        .identity()
        .is_some_and(|identity| identity.is_cookie_session())
    {
        return Ok(());
    }
    let allowed = ctx.state::<AllowedOrigins>().unwrap_or_default();
    if accepts_with_scheme(headers, uri, allowed.as_slice(), Some(scheme)) {
        return Ok(());
    }
    Err(AppErr::new(
        StatusCode::FORBIDDEN,
        "cross-site requests to a gRPC endpoint are refused; send from the app's own origin or use a Bearer token",
    )
    .with_code("rpc_cross_site_denied"))
}
