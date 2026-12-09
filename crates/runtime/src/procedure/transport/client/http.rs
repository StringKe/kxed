//! 转发到远程 `/_rpc` 的一次调用：值调用读 JSON，流式调用把 `item`、`error`、`done` 帧还原成元素流。

use super::RpcRouter;
use crate::procedure::API_HEADER;
use crate::procedure::{WireItem, WireOutput, CONFIRMATION_HEADER};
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
        if let Some(token) = self.token() {
            request = request.bearer_auth(token.expose_secret());
        }
        request = propagate_trace(request);
        let response = request.send().await.map_err(offline)?;
        let status =
            StatusCode::from_u16(response.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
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
        let status =
            StatusCode::from_u16(response.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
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

struct Reader {
    body: Bytes,
    buffer: String,
    finished: bool,
    seq: u64,
}

fn frames(body: Bytes) -> BoxStream<'static, Result<WireItem, AppErr>> {
    let reader = Reader {
        body,
        buffer: String::new(),
        finished: false,
        seq: 0,
    };
    stream::unfold(reader, |mut reader| async move {
        loop {
            if reader.finished {
                return None;
            }
            if let Some(end) = reader.buffer.find("\n\n") {
                let block: String = reader.buffer.drain(..end + 2).collect();
                match frame(&block) {
                    Frame::Item(value) => {
                        reader.seq += 1;
                        return Some((
                            Ok(WireItem {
                                value,
                                seq: reader.seq,
                                epoch: None,
                            }),
                            reader,
                        ));
                    }
                    Frame::Error(error) => {
                        reader.finished = true;
                        return Some((Err(error), reader));
                    }
                    Frame::Done => return None,
                    Frame::Skip => continue,
                }
            }
            match reader.body.next().await {
                Some(Ok(chunk)) => reader.buffer.push_str(&String::from_utf8_lossy(&chunk)),
                Some(Err(error)) => {
                    reader.finished = true;
                    return Some((Err(offline(error)), reader));
                }
                None => {
                    reader.finished = true;
                    return Some((Err(cut_off()), reader));
                }
            }
        }
    })
    .boxed()
}

enum Frame {
    Item(Value),
    Error(AppErr),
    Done,
    Skip,
}

/// 注释帧与 keep-alive 没有 `event:` 行，跳过。
fn frame(block: &str) -> Frame {
    let mut event = None;
    let mut data = String::new();
    for line in block.lines() {
        if let Some(name) = line.strip_prefix("event:") {
            event = Some(name.trim());
        } else if let Some(payload) = line.strip_prefix("data:") {
            data.push_str(payload.trim_start());
        }
    }
    let payload = || {
        serde_json::from_str::<Value>(&data)
            .ok()
            .and_then(|mut frame| frame.get_mut("payload").map(Value::take))
    };
    match event {
        Some("item") => Frame::Item(payload().unwrap_or(Value::Null)),
        Some("error") => {
            let body = payload().unwrap_or(Value::Null);
            Frame::Error(AppErr::from_body(status_of(&body), &body))
        }
        Some("done") => Frame::Done,
        _ => Frame::Skip,
    }
}

/// 帧里的错误体不带状态码，按 code 还原调用方会分支的几类。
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
    use parking_lot::Mutex;
    use std::sync::Arc;

    #[tokio::test]
    async fn rpc_remote_propagates_x_request_id_on_post_and_get() {
        let seen = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
        let seen_post = Arc::clone(&seen);
        let seen_get = Arc::clone(&seen);
        let app = Router::new()
            .route(
                "/_rpc/orders.ping",
                axum_post(move |headers: HeaderMap| {
                    let seen = Arc::clone(&seen_post);
                    async move {
                        seen.lock().push(
                            headers
                                .get("x-request-id")
                                .and_then(|v| v.to_str().ok())
                                .map(str::to_owned),
                        );
                        Json(serde_json::json!({ "ok": true }))
                    }
                }),
            )
            .route(
                "/_rpc/health",
                axum_get(move |headers: HeaderMap| {
                    let seen = Arc::clone(&seen_get);
                    async move {
                        seen.lock().push(
                            headers
                                .get("x-request-id")
                                .and_then(|v| v.to_str().ok())
                                .map(str::to_owned),
                        );
                        Json(serde_json::json!({ "status": "ok" }))
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let config = crate::procedure::RpcConfig {
            remote: Some(format!("http://{addr}")),
            ..Default::default()
        };
        let router = RpcRouter::new(&config, 1).unwrap();
        let req_ctx = kxed_core::RequestContext::new(
            "req-rpc-remote-99",
            kxed_core::plugin::AppState::default(),
        );
        kxed_core::audit::within_request(req_ctx, async {
            let out = router
                .post("orders.ping", serde_json::json!({}), None, None)
                .await
                .unwrap();
            assert!(matches!(out, WireOutput::Value(v) if v["ok"] == true));
            let val = router.get("/_rpc/health").await.unwrap();
            assert_eq!(val["status"], "ok");
        })
        .await;

        server.abort();
        assert_eq!(
            seen.lock().as_slice(),
            &[
                Some("req-rpc-remote-99".to_owned()),
                Some("req-rpc-remote-99".to_owned()),
            ]
        );
    }
}
