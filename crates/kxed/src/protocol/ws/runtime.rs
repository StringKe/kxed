use super::writer::ws_writer;
use super::MAX_WEBSOCKET_PAYLOAD;
use crate::protocol::connection::{
    log_connection_drain_timeout, log_protocol_error, new_admitted_connection,
};
use crate::{
    wait_for_watch, AppErr, AxumRouter, ConnInner, ConnectionOwnerGuard, ConnectionProtocol,
    ConnectionWire, Reject, RequestContext, Runtime, Ws, WsHandler, WsRoute,
};
use axum::extract::WebSocketUpgrade;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get as axum_get;
use futures_util::{FutureExt, StreamExt};
use kxed_core::ConnectionSink;
use std::future::Future;
use std::sync::Arc;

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
                                let request = connection_request_context(&request);
                                let scope = request.clone();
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
                                    let (ws, read_pump) =
                                        Ws::with_read_pump(stream, socket_sink, shutdown);
                                    let handler_ctx = ctx.clone();
                                    // handler 的同步段推迟到首次 poll，才落在 panic 作用域与请求作用域内。
                                    let invocation = async move {
                                        match handler {
                                            WsHandler::App(handler) => {
                                                handler(ws, handler_ctx).await
                                            }
                                            WsHandler::Plugin(handler) => handler(ws).await,
                                        }
                                    };
                                    let invocation = kxed_core::within_handler_future(
                                        kxed_core::audit::within_request(scope, invocation),
                                    );
                                    let writer_finished = tokio::select! {
                                        biased;
                                        _ = wait_for_watch(&mut connection_close) => false,
                                        _ = wait_for_watch(&mut task_shutdown) => false,
                                        result = alongside(invocation, read_pump) => {
                                            if let Err(error) = result {
                                                log_protocol_error(
                                                    "websocket",
                                                    "connection",
                                                    "finished",
                                                    ctx.request_context()
                                                        .map(RequestContext::request_id),
                                                    &error,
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
                                    ConnectionProtocol::WebSocket,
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

/// 读泵与 handler 同在 owner 里轮询，handler 不在 `recv` 时 ping 与 close 也得到应答，前提是没有未取走的预读数据帧：
/// 该帧占住预读位时读泵停读，后面的控制帧推迟到 `recv` 取走它。读泵先结束不结束连接，只推送的 handler 由 writer 的下一次写发现 socket 已关闭。
/// 两者共用一个 task 的 coop 预算，轮流先 poll：对端控制帧洪泛时读泵总有活干，固定先 poll 它会每次吃光预算、handler 永远拿不到。
async fn alongside<F: Future>(handler: F, read_pump: impl Future<Output = ()>) -> F::Output {
    let mut handler = std::pin::pin!(handler);
    let mut read_pump = std::pin::pin!(read_pump.fuse());
    let mut pump_first = false;
    std::future::poll_fn(|cx| {
        pump_first = !pump_first;
        if pump_first {
            let _ = read_pump.as_mut().poll(cx);
            return handler.as_mut().poll(cx);
        }
        let output = handler.as_mut().poll(cx);
        if output.is_pending() {
            let _ = read_pump.as_mut().poll(cx);
        }
        output
    })
    .await
}

/// upgrade 请求的 context 随 101 响应写完就被取消；连接沿用它的 request id、state 与身份，
/// 另起一个在连接清理时才取消的 cancellation。
fn connection_request_context(upgrade: &RequestContext) -> RequestContext {
    let connection =
        RequestContext::cancellable(Arc::<str>::from(upgrade.request_id()), upgrade.app_state());
    if let Some(identities) = upgrade.identities() {
        connection
            .set_identities(identities.clone())
            .expect("a fresh request context has no identity yet");
    }
    connection
}

pub(crate) fn is_websocket_upgrade(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(axum::http::header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
}

pub(crate) fn websocket_admission_rejection(reject: Reject) -> Response {
    let message = match reject {
        Reject::Busy => "WebSocket connection capacity is exhausted",
        _ => "application is not accepting traffic",
    };
    AppErr::new(StatusCode::SERVICE_UNAVAILABLE, message).into_response()
}

#[cfg(test)]
mod tests {
    use super::alongside;
    use std::time::Duration;

    #[tokio::test]
    async fn a_read_pump_flooded_with_control_frames_does_not_starve_the_handler() {
        let flooded = async {
            loop {
                tokio::task::consume_budget().await;
            }
        };
        let handler = async {
            for _ in 0..1_000 {
                tokio::task::consume_budget().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), alongside(handler, flooded))
            .await
            .expect("the handler finishes while the pump always has work");
    }
}
