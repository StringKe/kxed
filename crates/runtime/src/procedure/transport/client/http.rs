//! 转发到远程 `/_rpc` 的一次调用：值调用读 JSON，流式调用把 `item`、`error`、`done` 帧还原成元素流。

use super::RpcRouter;
use crate::procedure::transport::http::valid_epoch;
use crate::procedure::{WireItem, WireOutput, API_HEADER, CONFIRMATION_HEADER};
use axum::http::StatusCode;
use futures_util::stream::{self, BoxStream, StreamExt};
use kxed_core::{AppErr, ExposeSecret};
use serde_json::Value;

const EVENT_STREAM: &str = "text/event-stream";

impl RpcRouter {
    pub(super) async fn post(
        &self,
        name: &str,
        input: Value,
        key: Option<&str>,
        confirmation: Option<&str>,
        cursor: Option<String>,
    ) -> Result<WireOutput, AppErr> {
        let url = format!("{}/_rpc/{name}", self.remote);
        let mut request = self
            .http
            .post(url)
            .header(API_HEADER, self.api_version.to_string())
            .json(&input);
        if let Some(key) = key {
            request = request.header("idempotency-key", key);
        }
        if let Some(confirmation) = confirmation {
            request = request.header(CONFIRMATION_HEADER, confirmation);
        }
        if let Some(cursor) = cursor {
            request = request.header("last-event-id", cursor);
        }
        if let Some(token) = self.token() {
            request = request.bearer_auth(token.expose_secret());
        }
        request = propagate_trace(request);
        let response = request.send().await.map_err(offline)?;
        let status = response.status();
        if !status.is_success() {
            let body: Value = response.json().await.unwrap_or(Value::Null);
            return Err(AppErr::from_body(status, &body));
        }
        let streamed = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|kind| kind.to_str().ok())
            .is_some_and(|kind| kind.starts_with(EVENT_STREAM));
        if !streamed {
            return response
                .json()
                .await
                .map(WireOutput::Value)
                .map_err(offline);
        }
        Ok(WireOutput::Stream(frames(response.bytes_stream().boxed())))
    }

    pub(super) async fn get(&self, path: &str) -> Result<Value, AppErr> {
        let mut request = self.http.get(format!("{}{path}", self.remote));
        if let Some(token) = self.token() {
            request = request.bearer_auth(token.expose_secret());
        }
        request = propagate_trace(request);
        let response = request.send().await.map_err(offline)?;
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            Ok(body)
        } else {
            Err(AppErr::from_body(status, &body))
        }
    }
}

fn propagate_trace(mut request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    if let Some(request_id) = kxed_core::audit::current_request_id() {
        request = request.header("x-request-id", request_id);
    }
    if let Some(trace) = kxed_core::trace::current() {
        request = request.header("traceparent", trace.to_traceparent());
    }
    request
}

/// 远程不可达：立即失败，不排队，mutation 不自动重发。
fn offline(error: reqwest::Error) -> AppErr {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        format!("the remote kxed cannot be reached: {error}"),
    )
    .with_code("unavailable")
    .with_detail("reason", "offline")
}

type Bytes = BoxStream<'static, reqwest::Result<bytes::Bytes>>;

fn frames(body: Bytes) -> BoxStream<'static, Result<WireItem, AppErr>> {
    let reader = (body, bytes::BytesMut::new(), true);
    stream::unfold(Some(reader), |reader| async move {
        let (mut body, mut buffer, mut first) = reader?;
        let mut scanned = 0;
        loop {
            if let Some(end) = (scanned.max(1)..buffer.len()).find(|&i| {
                matches!(
                    (buffer[i - 1], buffer[i]),
                    (b'\r', b'\r') | (b'\n', b'\r' | b'\n')
                )
            }) {
                let block = buffer.split_to(end + 1);
                scanned = 0;
                let bytes = if std::mem::take(&mut first) {
                    block.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&block)
                } else {
                    &block[..]
                };
                match frame(bytes) {
                    Frame::Item(item) => return Some((Ok(item), Some((body, buffer, false)))),
                    Frame::Error(error) => return Some((Err(error), None)),
                    Frame::Done => return None,
                    Frame::Skip => continue,
                }
            }
            scanned = buffer.len();
            match body.next().await {
                Some(Ok(chunk)) => buffer.extend_from_slice(&chunk),
                Some(Err(error)) => return Some((Err(offline(error)), None)),
                None => return Some((Err(cut_off()), None)),
            }
        }
    })
    .boxed()
}

enum Frame {
    Item(WireItem),
    Error(AppErr),
    Done,
    Skip,
}

#[derive(serde::Deserialize)]
struct Payload {
    payload: Value,
    #[serde(default)]
    seq: u64,
    epoch: Option<String>,
}

fn frame(block: &[u8]) -> Frame {
    let invalid = || {
        Frame::Error(crate::procedure::placement::shape_mismatch(
            "invalid stream frame",
        ))
    };
    let Ok(block) = std::str::from_utf8(block) else {
        return invalid();
    };
    let mut event = None;
    let mut data = std::borrow::Cow::Borrowed("");
    for line in block.split(['\r', '\n']) {
        if let Some(name) = line.strip_prefix("event:") {
            event = Some(name.trim());
        } else if let Some(payload) = line.strip_prefix("data:") {
            let value = payload.strip_prefix(' ').unwrap_or(payload);
            if data.is_empty() {
                data = std::borrow::Cow::Borrowed(value);
            } else {
                data.to_mut().push('\n');
                data.to_mut().push_str(value);
            }
        }
    }
    match event {
        Some("done") => return Frame::Done,
        Some("item" | "error") if !data.trim_start().starts_with('{') => return invalid(),
        Some("item" | "error") => {}
        _ => return Frame::Skip,
    }
    let Ok(Payload {
        payload,
        seq,
        epoch,
    }) = serde_json::from_str(&data)
    else {
        return invalid();
    };
    if event == Some("error") {
        return Frame::Error(AppErr::from_body(status_of(&payload), &payload));
    }
    if epoch
        .as_deref()
        .is_some_and(|e| seq == 0 || !valid_epoch(e))
    {
        return invalid();
    }
    Frame::Item(WireItem {
        value: payload,
        seq,
        epoch,
    })
}

fn status_of(body: &Value) -> StatusCode {
    match body
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or_default()
    {
        "unauthorized" | "authentication_expired" | "authentication_stale" => {
            StatusCode::UNAUTHORIZED
        }
        "forbidden" => StatusCode::FORBIDDEN,
        "not_found" => StatusCode::NOT_FOUND,
        "validation_failed" => StatusCode::UNPROCESSABLE_ENTITY,
        "unavailable" | "topic_lagged" | "authentication_unavailable" => {
            StatusCode::SERVICE_UNAVAILABLE
        }
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// 连接在 `done` 之前断开：远程停机或网络中断，按不可达处理。
fn cut_off() -> AppErr {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "the remote stream ended without a done frame",
    )
    .with_code("unavailable")
    .with_detail("reason", "offline")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;
    use axum::routing::{get as axum_get, post as axum_post};
    use axum::{Json, Router};
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn each_sse_line_ending_and_chunk_boundary_preserves_the_items() {
        for eol in ["\r", "\n", "\r\n"] {
            for gap in [
                "\n\n", "\n\r", "\n\r\n", "\r\r", "\r\r\n", "\r\n\n", "\r\n\r", "\r\n\r\n",
            ] {
                for bom in ["", "\u{feff}"] {
                    let wire = bytes::Bytes::from(format!(
                        "{bom}event: item{eol}data: {{\"payload\":\"中\",{eol}data: \"seq\":2}}{gap}\
                         event: item{eol}data: {{\"payload\":3}}{gap}event: done{gap}"
                    ));
                    for split in 0..=wire.len() {
                        let chunks = [
                            wire.slice(..split),
                            bytes::Bytes::new(),
                            wire.slice(split..),
                        ];
                        let mut items = frames(stream::iter(chunks.map(Ok)).boxed());
                        let first = items.next().await.unwrap().unwrap();
                        assert_eq!(first.value, "中", "{eol:?} {gap:?} split={split}");
                        assert_eq!(first.seq, 2);
                        assert_eq!(items.next().await.unwrap().unwrap().value, 3);
                        assert!(items.next().await.is_none());
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn a_cr_terminates_the_frame_without_waiting_for_the_next_chunk() {
        use futures_util::FutureExt;
        let chunks = [
            bytes::Bytes::from_static(b"event: item\r"),
            bytes::Bytes::from_static(b"\ndata: {\"payload\":4}\r\r"),
        ];
        let mut items = frames(
            stream::iter(chunks.map(Ok))
                .chain(stream::pending())
                .boxed(),
        );
        let item = items.next().now_or_never().expect("complete frame");
        assert_eq!(item.unwrap().unwrap().value, 4);
    }

    #[tokio::test]
    async fn every_chunk_width_preserves_utf8_order_cursors_and_terminal_frames() {
        const ITEMS: &str = concat!(
            ": ping\n\nevent: item\ndata: {\"kind\":\"item\",\"payload\":\"中🍵\"}\n\n",
            "event: item\r\ndata: {\"kind\":\"item\",\"payload\":null,\r\n",
            "data: \"seq\":42,\"epoch\":\"e\"}\r\n\r\n"
        );
        for end in ["event: done\ndata: {\"kind\":\"done\"}\n\n", ""] {
            let wire = format!("{ITEMS}{end}");
            for width in 1..=wire.len() {
                let chunks = bytes::Bytes::copy_from_slice(wire.as_bytes());
                let parts = (0..chunks.len())
                    .step_by(width)
                    .map(move |i| Ok(chunks.slice(i..(i + width).min(chunks.len()))));
                let mut stream = frames(stream::iter(parts).boxed());
                let first = stream.next().await.unwrap().unwrap();
                assert_eq!(first.value, "中🍵", "width={width}");
                assert_eq!((first.seq, first.epoch), (0, None));
                let next = stream.next().await.unwrap().unwrap();
                assert_eq!(next.value, Value::Null);
                assert_eq!((next.seq, next.epoch.as_deref()), (42, Some("e")));
                if end.is_empty() {
                    let error = stream.next().await.unwrap().unwrap_err();
                    assert_eq!(error.detail("reason"), Some("offline"));
                }
                assert!(stream.next().await.is_none());
            }
        }
    }

    #[tokio::test]
    async fn invalid_items_and_remote_errors_terminate_without_a_synthetic_item() {
        for (frame, status) in [
            ("event: item\ndata: [1,42,\"e\"]", 502),
            ("event: error\ndata: [1,42,\"e\"]", 502),
            ("event: item\ndata: {}", 502),
            ("event: item\ndata: {\"payload\":1,\"seq\":7,\"epoch\":\"bad\\nid\"}", 502),
            ("event: item\ndata: {\"payload\":1,\"seq\":7,\"epoch\":\"\"}", 502),
            ("event: item\ndata: {\"payload\":1,\"epoch\":\"missing_seq\"}", 502),
            (&format!("event: item\ndata: {{\"payload\":1,\"seq\":7,\"epoch\":\"{}\"}}", "a".repeat(65)), 502),
            ("event: item\ndata: {", 502),
            ("event: error\ndata: {\"payload\":{\"error\":\"validation_failed\",\"status\":422,\"message\":\"无效\"}}", 422),
        ] {
            let input = format!("{frame}\n\nevent: item\ndata: {{\"payload\":1}}\n\n");
            let mut stream = frames(stream::iter([Ok(input.into())]).boxed());
            let error = stream.next().await.unwrap().unwrap_err();
            assert_eq!(error.status(), status);
            if status == 502 {
                assert_eq!(error.code(), Some("rpc_remote_mismatch"));
            }
            if status == 422 {
                assert_eq!(error.to_string(), "无效");
            }
            assert!(stream.next().await.is_none());
        }
    }

    async fn remote(app: Router) -> (RpcRouter, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let config = crate::procedure::RpcConfig {
            remote: Some(format!("http://{addr}")),
            ..Default::default()
        };
        (RpcRouter::new(&config, 1).unwrap(), server)
    }

    #[tokio::test]
    async fn only_the_initial_sse_bom_is_ignored_on_a_remote_subscription() {
        let app = Router::new().route(
            "/_rpc/orders.watch",
            axum_post(|| async {
                let wire = concat!(
                    "\u{feff}event: item\rdata: {\"payload\":\"订单\",\"seq\":3,\"epoch\":\"a\"}\r\r",
                    "\u{feff}event: item\ndata: {\"payload\":0}\n\n",
                    "event: done\r\n\r\n"
                );
                ([(axum::http::header::CONTENT_TYPE, EVENT_STREAM)], wire)
            }),
        );
        let (router, server) = remote(app).await;
        let output = router
            .call_keyed("orders.watch", serde_json::json!({}), None)
            .await
            .unwrap();
        let WireOutput::Stream(mut items) = output else {
            panic!("expected an SSE stream");
        };
        let item = items.next().await.unwrap().unwrap();
        assert_eq!(item.value, "订单");
        assert_eq!((item.seq, item.epoch.as_deref()), (3, Some("a")));
        assert!(items.next().await.is_none());
        server.abort();
    }

    #[tokio::test]
    async fn rpc_remote_propagates_x_request_id_on_post_and_get() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let respond = |response: Value| {
            let seen = seen.clone();
            move |headers: HeaderMap| {
                seen.lock()
                    .unwrap()
                    .push(headers.get("x-request-id").cloned());
                std::future::ready(Json(response.clone()))
            }
        };
        let app = Router::new()
            .route(
                "/_rpc/orders.ping",
                axum_post(respond(serde_json::json!({"ok": true}))),
            )
            .route(
                "/_rpc/health",
                axum_get(respond(serde_json::json!({"status": "ok"}))),
            );
        let (router, server) = remote(app).await;
        let req_ctx = kxed_core::RequestContext::new(
            "req-rpc-remote-99",
            kxed_core::plugin::AppState::default(),
        );
        kxed_core::audit::within_request(req_ctx, async {
            let out = router
                .call_keyed("orders.ping", serde_json::json!({}), None)
                .await
                .unwrap();
            assert!(matches!(out, WireOutput::Value(v) if v["ok"] == true));
            let val = router.get("/_rpc/health").await.unwrap();
            assert_eq!(val["status"], "ok");
        })
        .await;

        server.abort();
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            &[
                Some("req-rpc-remote-99".parse().unwrap()),
                Some("req-rpc-remote-99".parse().unwrap()),
            ]
        );
    }
}
