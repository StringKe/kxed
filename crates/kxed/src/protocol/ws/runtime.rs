use super::MAX_WEBSOCKET_PAYLOAD;
use crate::protocol::accept::{write_before_deadline, IDLE_LIVENESS_CHECK};
use crate::protocol::connection::{log_connection_drain_timeout, new_admitted_connection};
use crate::{
    event_json_category, event_websocket_text, validate_binary_frame, wait_for_watch, AppErr,
    AxumRouter, ClientFrameReceiver, ConnInner, ConnectionFrame, ConnectionOwnerGuard,
    ConnectionProtocol, ConnectionWire, Reject, RequestContext, Runtime, Ws, WsHandler, WsRoute,
};
use axum::extract::ws::Message;
use axum::extract::WebSocketUpgrade;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get as axum_get;
use futures_util::{Sink, SinkExt, StreamExt};
use kxed_core::ConnectionSink;
use kxed_presence::ClientFrame;
use std::sync::Arc;
use tokio::sync::watch;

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
                                    let ws = Ws::new(stream, socket_sink, shutdown);
                                    let invocation = match handler {
                                        WsHandler::App(handler) => handler(ws, ctx.clone()),
                                        WsHandler::Plugin(handler) => handler(ws),
                                    };
                                    let invocation =
                                        kxed_core::audit::within_request(scope, invocation);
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

async fn ws_writer<S: Sink<Message> + Unpin>(
    mut sink: S,
    mut receiver: ClientFrameReceiver,
    mut termination: watch::Receiver<bool>,
) {
    loop {
        let queued = match tokio::time::timeout(
            IDLE_LIVENESS_CHECK,
            receiver.recv_or_terminate(&mut termination),
        )
        .await
        {
            Ok(Some(queued)) => queued,
            Ok(None) => break,
            // 对端已关闭时第一次写换来 RST，下一次写失败，writer 结束后 owner 终止连接。
            Err(_) => {
                let ping = sink.send(Message::Ping(Default::default()));
                if !matches!(write_before_deadline(ping, "websocket").await, Some(Ok(()))) {
                    return;
                }
                continue;
            }
        };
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
        if !matches!(
            write_before_deadline(sink.send(message), "websocket").await,
            Some(Ok(()))
        ) {
            return;
        }
    }
    let _ = write_before_deadline(sink.send(Message::Close(None)), "websocket").await;
}

fn log_ws_writer_reject(reject: Reject) {
    tracing::error!(
        category = "validation",
        status = AppErr::from(reject).status().as_u16(),
        handler = "writer",
        protocol = "websocket",
        lifecycle = "encode",
        "protocol writer rejected a frame"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::accept::PEER_UNRESPONSIVE_TIMEOUT;
    use crate::{ClientFrameSender, ConnectionTermination};
    use axum::extract::ws::Utf8Bytes;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    struct StalledPeer;

    impl Sink<Message> for StalledPeer {
        type Error = std::convert::Infallible;

        fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }

        fn start_send(self: Pin<&mut Self>, _: Message) -> Result<(), Self::Error> {
            Ok(())
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }

        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_peer_that_stops_reading_releases_the_writer_at_the_deadline() {
        let termination = ConnectionTermination::new();
        let (sender, receiver) = ClientFrameSender::channel(
            Arc::new(tokio::sync::Semaphore::new(1 << 20)),
            termination.clone(),
        );
        sender
            .try_send_local_websocket_text(Utf8Bytes::from_static("pending"))
            .unwrap();
        let started = tokio::time::Instant::now();
        let finished = tokio::time::timeout(
            PEER_UNRESPONSIVE_TIMEOUT * 3,
            ws_writer(StalledPeer, receiver, termination.subscribe()),
        )
        .await;
        assert!(
            finished.is_ok(),
            "a stalled send must not hold the connection slot forever"
        );
        assert!(started.elapsed() >= PEER_UNRESPONSIVE_TIMEOUT);
    }

    /// 对端已关闭的 socket 接受第一次写，第二次写才报错，与内核收到 RST 后的行为一致。
    struct DepartedPeer {
        pings: usize,
    }

    impl Sink<Message> for DepartedPeer {
        type Error = std::io::Error;

        fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn start_send(mut self: Pin<&mut Self>, message: Message) -> Result<(), Self::Error> {
            assert!(
                matches!(message, Message::Ping(_)),
                "only liveness pings are written"
            );
            self.pings += 1;
            if self.pings > 1 {
                return Err(std::io::ErrorKind::BrokenPipe.into());
            }
            Ok(())
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_idle_writer_pings_and_ends_once_the_departed_peer_fails_a_write() {
        let termination = ConnectionTermination::new();
        let (_sender, receiver) = ClientFrameSender::channel(
            Arc::new(tokio::sync::Semaphore::new(1 << 20)),
            termination.clone(),
        );
        let started = tokio::time::Instant::now();
        tokio::time::timeout(
            IDLE_LIVENESS_CHECK * 3,
            ws_writer(DepartedPeer { pings: 0 }, receiver, termination.subscribe()),
        )
        .await
        .expect("a push-only connection must not outlive its departed peer");
        assert!(started.elapsed() >= IDLE_LIVENESS_CHECK * 2);
    }
}
