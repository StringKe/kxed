use super::{assets, runtime_error_response, viewer};
use crate::AppCtx;
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::CONTENT_TYPE;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::Router;
use kxed_livewire::{ClientKind, ClientMessage, Layout, LivewireRuntime, ProtocolError};
use std::sync::Arc;

mod page;
mod upload;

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
            async move { upload::upload(runtime.as_ref(), ctx, request).await }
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
        router = page::page_route(router, endpoint, path, runtime.clone(), layout.clone());
    }
    router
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
