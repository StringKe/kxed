use super::http::MAX_WEBSOCKET_PAYLOAD;
use crate::{
    create_connection, event_json_category, event_websocket_text, reject_status,
    validate_binary_frame, wait_for_watch, AxumRouter, ClientFrameReceiver, ConnCtx, ConnInner,
    ConnectionAdmission, ConnectionFrame, ConnectionOwnerGuard, ConnectionProtocol, ConnectionWire,
    HttpRequestBody, HttpRequestGuard, Reject, RequestContext, Runtime, Ws, WsHandler, WsRoute,
};
use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Request, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::get as axum_get;
use futures_util::{SinkExt, StreamExt};
use kxed_core::ConnectionSink;
use kxed_presence::ClientFrame;
use std::sync::Arc;
use tokio::sync::watch;

#[cfg(test)]
pub(crate) fn new_connection(runtime: &Arc<Runtime>) -> (ConnCtx, ClientFrameReceiver) {
    create_connection(runtime, ConnectionWire::Binary, None)
}

#[cfg(test)]
pub(crate) fn new_ws_connection(runtime: &Arc<Runtime>) -> (ConnCtx, ClientFrameReceiver) {
    create_connection(runtime, ConnectionWire::WebSocket, None)
}

pub(super) fn new_admitted_connection(
    runtime: &Arc<Runtime>,
    wire: ConnectionWire,
    _admission: &ConnectionAdmission,
    request: Option<RequestContext>,
) -> (ConnCtx, ClientFrameReceiver) {
    create_connection(runtime, wire, request)
}

pub(crate) fn track_http_requests(router: AxumRouter, runtime: Arc<Runtime>) -> AxumRouter {
    router.layer(axum::middleware::from_fn(
        move |mut request: Request, next: Next| {
            let runtime = runtime.clone();
            async move {
                let operations = is_operations_path(request.uri().path());
                let admission = if operations {
                    runtime.try_admit_http_operations()
                } else {
                    runtime.try_admit_http_request()
                };
                let admission = match admission {
                    Ok(admission) => admission,
                    Err(_) => return http_request_admission_rejection(),
                };
                let guard = HttpRequestGuard::new(runtime, admission);
                if !operations && !guard.is_accepting() {
                    let response = (
                        StatusCode::SERVICE_UNAVAILABLE,
                        "application is not accepting traffic",
                    )
                        .into_response();
                    return attach_request_guard(response, guard);
                }
                request.extensions_mut().insert(guard.request_context());
                let response = next.run(request).await;
                attach_request_guard(response, guard)
            }
        },
    ))
}

fn http_request_admission_rejection() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "application is not accepting HTTP requests",
    )
        .into_response()
}

fn is_operations_path(path: &str) -> bool {
    matches!(path, "/healthz" | "/readyz" | "/metrics")
}

fn attach_request_guard(mut response: Response, guard: HttpRequestGuard) -> Response {
    let request_id = axum::http::HeaderValue::from_str(guard.request_id())
        .expect("framework request IDs are valid HTTP header values");
    response.headers_mut().insert("x-request-id", request_id);
    response.map(|body| axum::body::Body::new(HttpRequestBody::new(body, guard)))
}

pub(crate) fn mount_ws_routes(
    mut router: AxumRouter,
    routes: &[WsRoute],
    runtime: Arc<Runtime>,
) -> AxumRouter {
    for route in routes {
        let handler = route.handler.clone();
        let get = route.get.clone();
        let runtime = runtime.clone();
        router = router.route(
            &route.path,
            axum_get(
                move |upgrade: std::result::Result<
                    WebSocketUpgrade,
                    axum::extract::ws::rejection::WebSocketUpgradeRejection,
                >,
                      request: RequestContext,
                      headers: axum::http::HeaderMap| {
                    let handler = handler.clone();
                    let get = get.clone();
                    let runtime = runtime.clone();
                    async move {
                        if !is_websocket_upgrade(&headers) {
                            return match get {
                                Some(get) => get(request).await,
                                None => {
                                    (StatusCode::UPGRADE_REQUIRED, "WebSocket upgrade required")
                                        .into_response()
                                }
                            };
                        }
                        let upgrade = match upgrade {
                            Ok(upgrade) => upgrade,
                            Err(rejection) => return rejection.into_response(),
                        };
                        let admission =
                            match runtime.try_admit_connection(ConnectionProtocol::WebSocket) {
                                Ok(admission) => admission,
                                Err(reject) => return websocket_admission_rejection(reject),
                            };
                        upgrade
                            .max_message_size(MAX_WEBSOCKET_PAYLOAD)
                            .max_frame_size(MAX_WEBSOCKET_PAYLOAD)
                            .on_upgrade(move |socket| async move {
                                let (sink, stream) = socket.split();
                                let (ctx, receiver) = new_admitted_connection(
                                    &runtime,
                                    ConnectionWire::WebSocket,
                                    &admission,
                                    Some(request),
                                );
                                let shutdown = runtime.shutdown_tx.subscribe();
                                let mut task_shutdown = shutdown.clone();
                                let task = async move {
                                    let _owner = ConnectionOwnerGuard(ctx.inner.clone());
                                    let mut connection_close = ctx.inner.termination.subscribe();
                                    let writer_close = connection_close.clone();
                                    let writer = ws_writer(sink, receiver, writer_close);
                                    tokio::pin!(writer);
                                    let socket_sink: Arc<dyn ConnectionSink> = ctx.inner.clone();
                                    let ws = Ws::new(stream, socket_sink, shutdown);
                                    let invocation = match handler {
                                        WsHandler::App(handler) => handler(ws, ctx.clone()),
                                        WsHandler::Plugin(handler) => handler(ws),
                                    };
                                    let writer_finished = tokio::select! {
                                        biased;
                                        _ = wait_for_watch(&mut connection_close) => false,
                                        _ = wait_for_watch(&mut task_shutdown) => false,
                                        result = invocation => {
                                            if let Err(error) = result {
                                                tracing::error!(
                                                    category = "app_error",
                                                    status = error.status().as_u16(),
                                                    handler = "connection",
                                                    protocol = "websocket",
                                                    lifecycle = "finished",
                                                    "protocol handler failed"
                                                );
                                            }
                                            false
                                        },
                                        () = &mut writer => true,
                                    };
                                    ctx.inner.terminate();
                                    drop(ctx);
                                    if !writer_finished
                                        && tokio::time::timeout(
                                            ConnInner::DRAIN_TIMEOUT,
                                            &mut writer,
                                        )
                                        .await
                                        .is_err()
                                    {
                                        log_connection_drain_timeout("websocket");
                                    }
                                };
                                runtime.track_connection_task(
                                    task,
                                    "websocket",
                                    "connection",
                                    admission,
                                );
                            })
                    }
                },
            ),
        );
    }
    router
}

fn is_websocket_upgrade(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(axum::http::header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
}

fn websocket_admission_rejection(reject: Reject) -> Response {
    let message = match reject {
        Reject::Busy => "WebSocket connection capacity is exhausted",
        _ => "application is not accepting traffic",
    };
    (StatusCode::SERVICE_UNAVAILABLE, message).into_response()
}

async fn ws_writer(
    mut sink: futures_util::stream::SplitSink<WebSocket, Message>,
    mut receiver: ClientFrameReceiver,
    mut termination: watch::Receiver<bool>,
) {
    while let Some(queued) = receiver.recv_or_terminate(&mut termination).await {
        let (frame, _permits) = queued.into_parts();
        let message = match frame {
            ConnectionFrame::Shared(frame @ ClientFrame::Event { .. }) => {
                let text = match event_websocket_text(&frame) {
                    Ok(text) => text,
                    Err(error) => {
                        tracing::error!(
                            category = event_json_category(error),
                            status = "rejected",
                            handler = "writer",
                            protocol = "websocket",
                            lifecycle = "encode",
                            "protocol writer could not encode an event"
                        );
                        continue;
                    }
                };
                Message::Text(text)
            }
            ConnectionFrame::Shared(frame @ ClientFrame::Bytes(_)) => {
                if let Err(reject) = validate_binary_frame(&frame) {
                    log_ws_writer_reject(reject);
                    continue;
                }
                let ClientFrame::Bytes(bytes) = frame else {
                    unreachable!();
                };
                Message::Binary(bytes)
            }
            ConnectionFrame::LocalWebSocketText(text) => Message::Text(text),
        };
        if sink.send(message).await.is_err() {
            return;
        }
    }
    let _ = sink.send(Message::Close(None)).await;
}

pub(super) fn log_connection_drain_timeout(protocol: &'static str) {
    tracing::warn!(
        category = "timeout",
        status = "aborted",
        handler = "writer",
        protocol,
        lifecycle = "drain",
        "protocol writer drain deadline elapsed"
    );
}

fn log_ws_writer_reject(reject: Reject) {
    tracing::error!(
        category = "validation",
        status = reject_status(reject),
        handler = "writer",
        protocol = "websocket",
        lifecycle = "encode",
        "protocol writer rejected a frame"
    );
}
