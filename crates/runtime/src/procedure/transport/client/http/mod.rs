//! 转发到远程 `/_rpc` 的一次调用：值调用读 JSON，流式调用把 `item`、`error`、`done` 帧还原成元素流。

use super::RpcRouter;
use crate::procedure::transport::http::valid_epoch;
use crate::procedure::{API_HEADER, CONFIRMATION_HEADER, WireItem, WireOutput};
use futures_util::stream::{self, BoxStream, StreamExt};
use kxed_core::http::StatusCode;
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
mod tests;
