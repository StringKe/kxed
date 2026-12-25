//! IPC 调用的统一流式与背压驱动器：值调用返回 Result，流式调用通过 sink 发送帧并在 256 帧窗口与 30 秒 lag 时限下工作。

use crate::host::{ClientHost, Source};
use futures_util::StreamExt;
use kxed_core::{AppErr, StatusCode};
use kxed_runtime::procedure::{self as procedure, Frame, ProcedureKind, WireOutput, encode_frame};
use serde_json::Value;
use std::time::Duration;

/// 订阅流连续 30 秒无确认即判定页面跟不上，发 `topic_lagged` 并关闭。
pub const LAG_LIMIT: Duration = Duration::from_secs(30);

/// 错误拒绝载荷：与 HTTP 错误响应体同形，另带 `status`。
pub fn rejection(error: AppErr) -> Value {
    wire(&Frame::Error(Box::new(error)))["payload"].take()
}

/// IPC 没有 HTTP 状态行，error 帧的载荷另带 `status`，页面拿到的 `RpcError.status` 与 fetch 一致。
pub fn wire(frame: &Frame) -> Value {
    let mut encoded = encode_frame(frame);
    if let Frame::Error(error) = frame {
        if let Some(fields) = encoded["payload"].as_object_mut() {
            fields.insert("status".to_owned(), Value::from(error.status().as_u16()));
        }
    }
    encoded
}

impl ClientHost {
    pub async fn run(
        &self,
        source: &Source<'_>,
        name: &str,
        input: Value,
        call_id: &str,
        idempotency_key: Option<&str>,
        sink: Option<impl Fn(Value) -> bool>,
    ) -> Result<Value, Value> {
        self.run_confirmed(source, name, input, call_id, idempotency_key, None, sink)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn run_confirmed(
        &self,
        source: &Source<'_>,
        name: &str,
        input: Value,
        call_id: &str,
        idempotency_key: Option<&str>,
        confirmation: Option<&str>,
        sink: Option<impl Fn(Value) -> bool>,
    ) -> Result<Value, Value> {
        let Some(sink) = sink else {
            let call = self.0.calls.open(source.label, call_id);
            let output = tokio::select! {
                () = call.cancel.cancelled() => Err(cancelled()),
                output = self.call_confirmed(source, name, input, idempotency_key, confirmation) => output,
            };
            self.0.calls.close(source.label, call_id, &call);
            return match output.map_err(rejection)? {
                WireOutput::Value(value) => Ok(value),
                WireOutput::Stream(_) => Err(rejection(
                    AppErr::bad_request(format!("`{name}` streams; pass an onFrame Channel"))
                        .with_code("rpc_channel_required"),
                )),
            };
        };
        let call = self.0.calls.open(source.label, call_id);
        let output = tokio::select! {
            () = call.cancel.cancelled() => return Ok(Value::Null),
            output = self.call_confirmed(source, name, input, idempotency_key, confirmation) => output,
        };
        let subscription = procedure::find(name).is_some_and(|registration| {
            registration.descriptor.kind == ProcedureKind::Subscription
        });
        let mut frames = match output {
            Ok(output) => procedure::frames(output).boxed(),
            Err(error) => futures_util::stream::iter([Frame::Error(Box::new(error))]).boxed(),
        };
        let lag_limit = self.lag_limit();
        loop {
            let permit = tokio::select! {
                () = call.cancel.cancelled() => break,
                permit = tokio::time::timeout(lag_limit, call.window.acquire()), if subscription => permit,
                permit = call.window.acquire(), if !subscription => Ok(permit),
            };
            let Ok(Ok(permit)) = permit else {
                sink(wire(&Frame::Error(Box::new(lagged()))));
                break;
            };
            permit.forget();
            let frame = tokio::select! {
                () = call.cancel.cancelled() => break,
                frame = frames.next() => frame,
            };
            let Some(frame) = frame else { break };
            let last = !matches!(frame, Frame::Item { .. });
            if !sink(wire(&frame)) || last {
                break;
            }
        }
        self.0.calls.close(source.label, call_id, &call);
        Ok(Value::Null)
    }

    pub fn cancel(&self, label: &str, call_id: &str) {
        self.0.calls.cancel(label, call_id);
    }

    pub fn ack(&self, label: &str, call_id: &str, n: u32) {
        self.0.calls.ack(label, call_id, n);
    }

    pub fn cancel_webview(&self, label: &str) {
        self.0.calls.cancel_webview(label);
    }

    pub fn open_calls(&self) -> usize {
        self.0.calls.len()
    }
}

pub fn cancelled() -> AppErr {
    AppErr::new(
        StatusCode::from_u16(499).unwrap_or(StatusCode::BAD_REQUEST),
        "the call was cancelled by the page",
    )
    .with_code("rpc_cancelled")
}

pub fn lagged() -> AppErr {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "the page stopped acknowledging frames, so the subscription was closed",
    )
    .with_code("topic_lagged")
}
