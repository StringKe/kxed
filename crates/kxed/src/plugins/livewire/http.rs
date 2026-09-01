use super::{assets, mount_error_response, runtime_error_response, session_cookie, viewer};
use crate::{AppCtx, Identity};
use axum::body::Body;
use axum::extract::{OriginalUri, Request};
use axum::http::header::CONTENT_TYPE;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::Router;
use kxed_livewire::{
    ClientKind, ClientMessage, Layout, LivewireRuntime, ProtocolError, UploadCredentials,
};
use std::sync::Arc;

pub(super) fn router(endpoint: &str, runtime: Arc<LivewireRuntime>, layout: Layout) -> Router {
    let post_runtime = runtime.clone();
    let query_runtime = runtime.clone();
    let methods = post(move |ctx: AppCtx, request: Request| {
        let runtime = post_runtime.clone();
        async move {
            match decode(runtime.as_ref(), request).await {
                Ok(message) => handle(runtime.as_ref(), ctx, message).await,
                Err(response) => *response,
            }
        }
    })
    .fallback(move |ctx: AppCtx, request: Request| {
        let runtime = query_runtime.clone();
        async move {
            if request.method().as_str() != "QUERY" {
                return StatusCode::METHOD_NOT_ALLOWED.into_response();
            }
            match decode(runtime.as_ref(), request).await {
                Ok(message) if message.kind == ClientKind::Query => {
                    handle(runtime.as_ref(), ctx, message).await
                }
                Ok(_) => protocol_error_response(ProtocolError::InvalidOperations),
                Err(response) => *response,
            }
        }
    });
    let mut router = Router::new().route(endpoint, methods);
    let upload_runtime = runtime.clone();
    router = router.route(
        &format!("{endpoint}/upload"),
        post(move |ctx: AppCtx, request: Request| {
            let runtime = upload_runtime.clone();
            async move { upload(runtime.as_ref(), ctx, request).await }
        }),
    );
    router = router.route(&format!("{endpoint}/runtime.js"), get(assets::runtime));
    router = router.route(&format!("{endpoint}/style.css"), get(assets::style));
    let asset_layout = layout.clone();
    let asset_runtime = runtime.clone();
    router = router.route(
        &format!("{endpoint}/assets/{{*asset}}"),
        get(
            move |axum::extract::Path(asset): axum::extract::Path<String>| {
                let layout = asset_layout.clone();
                let runtime = asset_runtime.clone();
                async move { assets::layout(layout, runtime, asset).await }
            },
        ),
    );
    for path in runtime.paths() {
        router = page_route(router, endpoint, path, runtime.clone(), layout.clone());
    }
    router
}

async fn upload(
    runtime: &LivewireRuntime,
    ctx: AppCtx,
    request: Request,
) -> axum::response::Response {
    let headers = request.headers();
    let credentials = match upload_credentials(headers) {
        Ok(credentials) => credentials,
        Err(()) => return runtime_error_response(kxed_livewire::RuntimeError::InvalidUpload),
    };
    let limit = runtime.config().max_upload_bytes;
    let bytes = match axum::body::to_bytes(request.into_body(), limit).await {
        Ok(bytes) => bytes.to_vec(),
        Err(_) => {
            return runtime_error_response(kxed_livewire::RuntimeError::ResourceLimit {
                resource: "upload_bytes",
                limit,
            })
        }
    };
    let identity = ctx.identity();
    match runtime
        .upload(credentials, bytes, &viewer(identity.as_deref()))
        .await
    {
        Ok(uploaded) => (StatusCode::OK, axum::Json(uploaded)).into_response(),
        Err(error) => runtime_error_response(error),
    }
}

fn upload_credentials(headers: &axum::http::HeaderMap) -> Result<UploadCredentials, ()> {
    let text = |name: &'static str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .filter(|value| !value.is_empty())
            .ok_or(())
    };
    Ok(UploadCredentials {
        page: text("x-kxed-page")?.to_string(),
        connection: text("x-kxed-connection")?.to_string(),
        csrf: text("x-kxed-csrf")?.to_string(),
        revision: text("x-kxed-revision")?.parse().map_err(|_| ())?,
        field: percent_decode(text("x-kxed-upload-field")?)?,
        name: percent_decode(text("x-kxed-upload-name")?)?,
        content_type: percent_decode(
            headers
                .get("x-kxed-upload-type")
                .and_then(|value| value.to_str().ok())
                .unwrap_or(""),
        )?,
    })
}

fn percent_decode(value: &str) -> Result<String, ()> {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(());
            }
            let high = hex(bytes[index + 1]).ok_or(())?;
            let low = hex(bytes[index + 2]).ok_or(())?;
            output.push(high * 16 + low);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).map_err(|_| ())
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn page_route(
    router: Router,
    endpoint: &str,
    path: String,
    runtime: Arc<LivewireRuntime>,
    layout: Layout,
) -> Router {
    let route = path.clone();
    let endpoint = endpoint.to_string();
    router.route(
        &route,
        get(
            move |ctx: AppCtx, OriginalUri(uri): OriginalUri, headers: axum::http::HeaderMap| {
                let runtime = runtime.clone();
                let layout = layout.clone().endpoint(endpoint.clone());
                async move {
                    let identity = ctx.identity();
                    render_page(
                        runtime,
                        layout,
                        uri.path(),
                        uri.query(),
                        identity.as_deref(),
                        headers,
                    )
                    .await
                }
            },
        ),
    )
}

async fn render_page(
    runtime: Arc<LivewireRuntime>,
    layout: Layout,
    path: &str,
    query: Option<&str>,
    identity: Option<&Identity>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    match session_cookie::mount(runtime.as_ref(), path, query, viewer(identity), &headers).await {
        Ok(mounted) => match layout.document(path, &mounted).to_html() {
            Ok(html) => match runtime.check_document_html(&html) {
                Ok(()) => session_cookie::page_response(html, &mounted.session),
                Err(error) => {
                    let _ = runtime.drop_page(&mounted.page).await;
                    runtime_error_response(error)
                }
            },
            Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
        },
        Err(error) => mount_error_response(error),
    }
}

async fn handle(
    runtime: &LivewireRuntime,
    ctx: AppCtx,
    message: ClientMessage,
) -> axum::response::Response {
    let identity = ctx.identity();
    match runtime.handle(message, &viewer(identity.as_deref())).await {
        Ok(response) => match runtime.encode_response(&response) {
            Ok(bytes) => json_bytes(StatusCode::OK, bytes),
            Err(error) => runtime_error_response(error),
        },
        Err(error) => runtime_error_response(error),
    }
}

// Err 分支携带完整 axum Response（>= 128 字节），装箱避免 Ok 路径为罕见错误路径付出栈拷贝成本。
async fn decode(
    runtime: &LivewireRuntime,
    request: Request,
) -> Result<ClientMessage, Box<axum::response::Response>> {
    let limit = runtime.config().max_request_bytes;
    let body = axum::body::to_bytes(request.into_body(), limit)
        .await
        .map_err(|_| {
            Box::new(protocol_error_response(ProtocolError::MessageTooLarge {
                limit,
            }))
        })?;
    runtime
        .decode_message(&body)
        .map_err(|error| Box::new(protocol_error_response(error)))
}

fn protocol_error_response(error: ProtocolError) -> axum::response::Response {
    let status = match error {
        ProtocolError::MessageTooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
        _ => StatusCode::BAD_REQUEST,
    };
    json_bytes(
        status,
        serde_json::to_vec(&serde_json::json!({ "error": error.to_string() }))
            .expect("Livewire protocol error JSON"),
    )
}

pub(super) fn json_bytes(status: StatusCode, bytes: Vec<u8>) -> axum::response::Response {
    (
        status,
        [(CONTENT_TYPE, "application/json; charset=utf-8")],
        Body::from(bytes),
    )
        .into_response()
}
