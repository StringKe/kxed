use super::deflate::WsUpgrade;
use super::writer::ws_writer;
use super::{websocket_admission_rejection, MAX_WEBSOCKET_PAYLOAD, WEBSOCKET_READ_BUFFER};
use crate::connection::{ConnInner, ConnectionOwnerGuard, ConnectionWire};
use crate::protocol::accept::IDLE_LIVENESS_CHECK;
use crate::protocol::connection::{
    log_connection_drain_timeout, log_protocol_error, new_admitted_connection,
};
use crate::protocol::http::TraceParent;
use crate::protocol::read_timeout::{record_read_timeout, ReadTimeout};
use crate::protocol::Ws;
use crate::server::metrics::shutdown::ShutdownSurface;
use crate::server::{wait_for_watch, ConnectionAdmission, ConnectionProtocol, Runtime, WsRoute};
use crate::AppErr;
use axum::extract::ws::Message;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get as axum_get;
use axum::Router as AxumRouter;
use futures_util::{FutureExt, Sink, Stream, StreamExt};
use kxed_core::RequestContext;
use kxed_core::{ClientIp, ConnectionSink, ReadPumpExit, WsHandlerFn};
use std::future::Future;
use std::net::IpAddr;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

struct WsConnContext {
    runtime: Arc<Runtime>,
    handler: WsHandlerFn,
    route: Arc<str>,
    admission: ConnectionAdmission,
    request: RequestContext,
    protocol: Option<Arc<str>>,
    requested: Vec<Arc<str>>,
    source: Option<IpAddr>,
    handshake_trace: Option<TraceParent>,
}

pub(crate) fn mount_ws_routes(
    mut router: AxumRouter,
    routes: &[WsRoute],
    runtime: Arc<Runtime>,
) -> AxumRouter {
    for route in routes {
        let handler = route.handler.clone();
        let get = route.get.clone();
        let protocols = route.protocols.clone();
        let runtime = runtime.clone();
        let path = Arc::<str>::from(route.path.as_str());
        router = router.route(
            &route.path,
            axum_get(
                move |upgrade: WsUpgrade,
                      client: Option<ClientIp>,
                      request: RequestContext,
                      headers: axum::http::HeaderMap| {
                    let handler = handler.clone();
                    let get = get.clone();
                    let protocols = protocols.clone();
                    let runtime = runtime.clone();
                    let path = path.clone();
                    async move {
                        let upgrade = match upgrade {
                            WsUpgrade::NotUpgrade => {
                                return match get {
                                    Some(get) => get(request).await,
                                    None => {
                                        (StatusCode::UPGRADE_REQUIRED, "WebSocket upgrade required")
                                            .into_response()
                                    }
                                };
                            }
                            WsUpgrade::Rejected(response) => return response,
                            other => other,
                        };
                        let requested = requested_protocols(&headers);
                        let handshake_trace = handshake_trace(&headers);
                        // 来源配额与 handler 的 `ws.client_ip()` 都按 Security 还原的客户端地址，而不是反向代理自己。
                        let source = client.map(|ClientIp(ip)| ip);
                        let admission = match runtime
                            .try_admit_connection(ConnectionProtocol::WebSocket, source)
                        {
                            Ok(admission) => admission,
                            Err(reject) => return websocket_admission_rejection(reject),
                        };
                        let mut conn = WsConnContext {
                            runtime,
                            handler,
                            route: path,
                            admission,
                            request,
                            protocol: None,
                            requested,
                            source,
                            handshake_trace,
                        };
                        match upgrade {
                            WsUpgrade::Plain(upgrade) => {
                                let upgrade = upgrade.protocols(protocols);
                                conn.protocol = upgrade
                                    .selected_protocol()
                                    .and_then(|value| value.to_str().ok())
                                    .map(Arc::<str>::from);
                                upgrade
                                    .read_buffer_size(WEBSOCKET_READ_BUFFER)
                                    .max_message_size(MAX_WEBSOCKET_PAYLOAD)
                                    .max_frame_size(MAX_WEBSOCKET_PAYLOAD)
                                    .on_upgrade(move |socket| async move {
                                        let (sink, stream) = socket.split();
                                        spawn_ws_connection(sink, stream, conn);
                                    })
                            }
                            WsUpgrade::Deflate(upgrade) => {
                                let upgrade = upgrade
                                    .protocols(protocols)
                                    .max_payload(MAX_WEBSOCKET_PAYLOAD);
                                conn.protocol = upgrade.selected_protocol();
                                upgrade.on_upgrade(move |sink, stream| async move {
                                    spawn_ws_connection(sink, stream, conn);
                                })
                            }
                            WsUpgrade::NotUpgrade | WsUpgrade::Rejected(_) => unreachable!(),
                        }
                    }
                },
            ),
        );
    }
    router
}

fn spawn_ws_connection<S, R>(sink: S, stream: R, conn: WsConnContext)
where
    S: Sink<Message> + Unpin + Send + 'static,
    R: Stream<Item = Result<Message, axum::Error>> + Send + 'static,
{
    let WsConnContext {
        runtime,
        handler,
        route,
        admission,
        request,
        protocol,
        requested,
        source,
        handshake_trace,
    } = conn;
    let request = connection_request_context(&request);
    let request_id = Arc::<str>::from(request.request_id());
    let scope = request.clone();
    let read_idle = runtime.limits.websocket_read_idle_timeout;
    let (ctx, receiver) = new_admitted_connection(
        &runtime,
        ConnectionWire::WebSocket,
        &admission,
        Some(request),
    );
    let shutdown = runtime.shutdown_tx.subscribe();
    let mut task_shutdown = shutdown.clone();
    let oversized_request = request_id.clone();
    let metrics_runtime = Arc::downgrade(&runtime);
    let task = async move {
        let _owner = ConnectionOwnerGuard(ctx.inner.clone());
        let mut connection_close = ctx.inner.termination.subscribe();
        let writer = ws_writer(
            sink,
            receiver,
            ctx.inner.termination.clone(),
            ping_interval(read_idle),
        );
        tokio::pin!(writer);
        let socket_sink: Arc<dyn ConnectionSink> = ctx.inner.clone();
        let termination = ctx.inner.termination.clone();
        // 超限即终止连接、handler 随之被取消，拿不到 400 的 `Err`；连接结束日志在这里按对端错误记一次。
        let stream = stream.inspect(move |message| {
            let Err(error) = message else { return };
            if kxed_core::is_message_too_big(error) && !termination.is_message_too_big() {
                log_protocol_error(
                    "websocket",
                    "connection",
                    "finished",
                    Some(&*oversized_request),
                    &AppErr::new(StatusCode::BAD_REQUEST, error.to_string()),
                );
                termination.request_message_too_big();
            }
        });
        let (ws, read_pump) = Ws::with_read_pump(stream, socket_sink, shutdown, Some(read_idle));
        let ws = ws
            .with_protocol(protocol)
            .with_handshake_protocols(requested)
            .with_client_ip(source)
            .with_connection_id(kxed_core::ConnectionId::new(ctx.inner.id().0));
        // handler 的同步段推迟到首次 poll，才落在 panic 作用域与请求作用域内。
        let invocation = async move { handler(ws).await };
        let invocation = kxed_core::within_handler_future(
            ("ws", route.to_string()),
            kxed_core::audit::within_request(scope, invocation),
        );
        let run = alongside(invocation, read_pump);
        tokio::pin!(run);
        let mut stopping = false;
        // 停机时 `Ws::recv` 停止返回新消息，处理中的消息仍可回复；
        // `writer` 排在 `run` 前，保证 ack 等已入队出站帧在 handler 后续工作前立即写出。
        let (writer_finished, cut) = loop {
            tokio::select! {
                biased;
                _ = wait_for_watch(&mut connection_close) => break (false, true),
                _ = wait_for_watch(&mut task_shutdown), if !stopping => {
                    ctx.inner.termination.note(kxed_core::CloseReason::ServiceRestart);
                    stopping = true;
                }
                () = &mut writer => break (true, stopping),
                finished = &mut run => {
                    log_finished(&ctx.inner, ctx.request_context(), finished);
                    break (false, false);
                }
            }
        };
        if !stopping && *task_shutdown.borrow() {
            ctx.inner
                .termination
                .note(kxed_core::CloseReason::ServiceRestart);
            stopping = true;
        }
        if let Some(runtime) = metrics_runtime.upgrade() {
            runtime
                .shutdown_metrics
                .connection_closed(ShutdownSurface::Ws, stopping, cut);
        }
        ctx.inner.terminate();
        drop(ctx);
        if !writer_finished
            && tokio::time::timeout(ConnInner::DRAIN_TIMEOUT, &mut writer)
                .await
                .is_err()
        {
            log_connection_drain_timeout("websocket");
        }
    };
    runtime.track_connection_task_with_trace(
        task,
        ConnectionProtocol::WebSocket,
        "connection",
        admission,
        request_id,
        handshake_trace,
    );
}

enum Alongside<T> {
    Handler(T),
    ReadIdle,
}

fn log_finished(
    inner: &ConnInner,
    request: Option<&RequestContext>,
    finished: Alongside<std::result::Result<(), AppErr>>,
) {
    let request_id = request.map(RequestContext::request_id);
    match finished {
        Alongside::Handler(Err(_)) if inner.termination.is_message_too_big() => {}
        Alongside::Handler(Err(error)) => {
            log_protocol_error("websocket", "connection", "finished", request_id, &error);
        }
        Alongside::Handler(Ok(())) => {}
        Alongside::ReadIdle => record_read_timeout("websocket", ReadTimeout::ReadIdle, request_id),
    }
}

/// 服务端按固定节奏发 Ping，有出站流量时也不停：对端的 Pong 是读空闲计时唯一可靠的入站信号。
fn ping_interval(read_idle: Duration) -> Duration {
    IDLE_LIVENESS_CHECK.min(read_idle / 4)
}

/// 读泵与 handler 同在 owner 里轮询，轮流先 poll 防止控制帧洪泛吃光 coop 预算。
async fn alongside<F: Future>(
    handler: F,
    read_pump: impl Future<Output = ReadPumpExit>,
) -> Alongside<F::Output> {
    let mut handler = std::pin::pin!(handler);
    let mut read_pump = std::pin::pin!(read_pump.fuse());
    let mut pump_first = false;
    std::future::poll_fn(|cx| {
        pump_first = !pump_first;
        let mut idle = |cx: &mut std::task::Context<'_>| {
            matches!(
                read_pump.as_mut().poll(cx),
                Poll::Ready(ReadPumpExit::IdleTimeout)
            )
        };
        if pump_first && idle(cx) {
            return Poll::Ready(Alongside::ReadIdle);
        }
        if let Poll::Ready(output) = handler.as_mut().poll(cx) {
            return Poll::Ready(Alongside::Handler(output));
        }
        if !pump_first && idle(cx) {
            return Poll::Ready(Alongside::ReadIdle);
        }
        Poll::Pending
    })
    .await
}

/// 提取 WS 握手请求的父 trace 上下文：OTel 启用时优先取当前 `http.request` span 上下文，否则解析握手请求头 `traceparent`。
fn handshake_trace(headers: &axum::http::HeaderMap) -> Option<TraceParent> {
    kxed_core::trace::current()
        .map(|trace| TraceParent {
            trace_id: trace.trace_id,
            parent_id: trace.span_id,
            flags: trace.flags,
        })
        .or_else(|| crate::protocol::http::trace::trace_parent(headers))
}

/// upgrade 请求的 context 随 101 响应写完就被取消；连接沿用它的 request id、state 与安全上下文，另起一个在连接清理时才取消的 cancellation。
fn connection_request_context(upgrade: &RequestContext) -> RequestContext {
    upgrade.fork_cancellable(
        upgrade.app_state(),
        tokio_util::sync::CancellationToken::new(),
    )
}

/// 客户端在握手请求里声明的全部子协议：适配器从 `bearer.<token>` 取 Bearer 凭据，协商回显只从路由声明的列表里选，不受这里的动态项影响。
fn requested_protocols(headers: &axum::http::HeaderMap) -> Vec<Arc<str>> {
    headers
        .get_all(axum::http::header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .filter(|protocol| !protocol.is_empty())
        .map(Arc::<str>::from)
        .collect()
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod runtime_tests;
