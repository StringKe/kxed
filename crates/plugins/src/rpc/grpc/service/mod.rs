//! gRPC 线协议：请求是 5 字节头加 protobuf，响应同格式并以 trailers 结束；消息按 descriptor 动态编解码。

mod frame;

use self::frame::{envelope, error_trailers, ok_trailers, unframe, write_error_headers};
use crate::rpc::grpc::{GrpcState, Method};
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::stream::{BoxStream, StreamExt};
use http_body::Frame;
use http_body_util::StreamBody;
use kxed_core::{
    accepts_with_trusted_host, AllowedOrigins, AppCtx, AppErr, IdempotencyKeyHeader, RequestScheme,
    TrustedForwardedHost,
};
use kxed_runtime::procedure::{
    BearerResolution, CallMeta, CallRequest, Capabilities, Credential, Origin, Session, WireItem,
    WireOutput, CONFIRMATION_HEADER,
};
use prost::Message;
use prost_reflect::{DynamicMessage, Kind, MessageDescriptor, SerializeOptions};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::sync::Arc;

#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle(
    State(state): State<Arc<GrpcState>>,
    Path(method): Path<String>,
    uri: Uri,
    scheme: RequestScheme,
    trusted_host: Option<axum::Extension<TrustedForwardedHost>>,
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
    let trusted_host = trusted_host.as_ref().map(|axum::Extension(host)| host);
    if let Err(error) = check_cookie_origin(&ctx, &headers, &uri, scheme, trusted_host) {
        return error_response(error);
    }
    let api_version = CallMeta::api_version_from_headers(&headers);
    let Some(method) = state.methods.get(&method) else {
        let error = Session::check_api_version(&ctx, api_version)
            .err()
            .unwrap_or_else(|| AppErr::new(StatusCode::NOT_FOUND, "no such gRPC method"));
        return error_response(error);
    };
    if let Err(error) = Session::check_api_version(&ctx, api_version) {
        return error_response(error);
    }
    let credential = match credential(&ctx, &headers).await {
        Ok(credential) => credential,
        Err(error) => return error_response(error),
    };
    let payload = match unframe(&body) {
        Ok(payload) => payload,
        Err(error) => return error_response(error),
    };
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
    let idempotency_key = match IdempotencyKeyHeader::client_key(&headers) {
        Ok(key) => key.map(Into::into),
        Err(error) => return error_response(error),
    };
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let meta = CallMeta {
        idempotency_key,
        api_version,
        confirmation: text(CONFIRMATION_HEADER).map(Into::into),
        transport: "grpc",
    };
    let input = match decode_input(method, &payload, &state.omittable_repeated) {
        Ok(input) => input,
        Err(decode_error) => {
            let request =
                CallRequest::new(method.procedure.to_owned(), Value::Null).with_meta(meta);
            let error = session.reject_decode_error(request, decode_error).await;
            return error_response(error);
        }
    };
    let request = CallRequest::new(method.procedure.to_owned(), input).with_meta(meta);
    match session.call(request).await {
        Ok(WireOutput::Value(value)) => unary(method, value),
        Ok(WireOutput::Stream(stream)) => streaming(method, stream),
        Err(error) => error_response(error),
    }
}

fn decode_input(
    method: &Method,
    payload: &Bytes,
    omittable_repeated: &BTreeMap<String, BTreeSet<String>>,
) -> Result<Value, AppErr> {
    let message = DynamicMessage::decode(method.input.clone(), payload.as_ref()).map_err(|e| {
        AppErr::bad_request(format!(
            "the gRPC payload does not match `{}`: {e}",
            method.input.full_name()
        ))
    })?;
    let options = SerializeOptions::new()
        .skip_default_fields(false)
        .stringify_64_bit_integers(false)
        .use_proto_field_name(true);
    let mut input = message
        .serialize_with_options(serde_json::value::Serializer, &options)
        .map_err(|e| {
            AppErr::bad_request(format!("the gRPC payload cannot be read as JSON: {e}"))
        })?;
    strip_omittable_empty_repeated(&method.input, &mut input, omittable_repeated);
    if method.wrap_input {
        input = input.get("value").cloned().unwrap_or(Value::Null);
    }
    Ok(input)
}

/// 原生 proto3 `repeated` 在线缆上无法区分缺席与显式 `[]`：仅对非 `required`（如 `Option<Vec<T>>`）的空数组按缺席剥离。
fn strip_omittable_empty_repeated(
    desc: &MessageDescriptor,
    value: &mut Value,
    omittable_repeated: &BTreeMap<String, BTreeSet<String>>,
) {
    let Some(map) = value.as_object_mut() else {
        return;
    };
    if let Some(fields) = omittable_repeated.get(desc.full_name()) {
        for name in fields {
            if map
                .get(name)
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
            {
                map.remove(name);
            }
        }
    }
    for field in desc.fields() {
        let Kind::Message(nested) = field.kind() else {
            continue;
        };
        let Some(entry) = map.get_mut(field.name()) else {
            continue;
        };
        if field.is_list() {
            if let Some(items) = entry.as_array_mut() {
                for item in items {
                    strip_omittable_empty_repeated(&nested, item, omittable_repeated);
                }
            }
        } else {
            strip_omittable_empty_repeated(&nested, entry, omittable_repeated);
        }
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
