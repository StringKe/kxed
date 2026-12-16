//! 每次 procedure 调用在统一入口计数，适配器不各自埋点：名字、传输、来源与结果在同一处产出，跨传输比较才有意义。`outcome` 取 `ok` 或 `AppErr` 的机器码，没有机器码时取状态码类别。
//! 流另按帧计数，区分「调用多」与「单条流很长」；两者都由 runtime 安装的 recorder 导出。

use super::{Caller, WireItem};
use futures_util::stream::{BoxStream, StreamExt};
use kxed_core::{AppErr, StatusCode};

pub(crate) const CALLS: &str = "kxed_procedure_calls_total";
pub(crate) const STREAM_FRAMES: &str = "kxed_procedure_stream_frames_total";

pub(crate) fn describe() {
    metrics::describe_counter!(
        CALLS,
        "Procedure calls through the shared pipeline, by name, transport, origin and outcome."
    );
    metrics::describe_counter!(
        STREAM_FRAMES,
        "Frames written to procedure streams, by name and transport."
    );
}

/// 固定标签在调用前取一次：适配器名为空时（进程内、Task 与 Resident 的委托调用）用来源名，两者因此总有一个能读出调用从哪来。
#[derive(Clone, Copy)]
pub(crate) struct Labels {
    transport: &'static str,
    origin: &'static str,
}

impl Labels {
    pub(crate) fn of(caller: &Caller) -> Self {
        let origin = caller.label();
        let transport = match caller.meta().transport {
            "" => origin,
            transport => transport,
        };
        Self { transport, origin }
    }

    pub(crate) fn transport(self) -> &'static str {
        self.transport
    }
}

pub(crate) fn call(name: &'static str, labels: Labels, failure: Option<&AppErr>) {
    let outcome = outcome(failure);
    metrics::counter!(
        CALLS,
        "name" => name,
        "transport" => labels.transport,
        "origin" => labels.origin,
        "outcome" => outcome,
    )
    .increment(1);
}

/// 流在建立时已计入一次调用成功，后续产出的每一帧单独计入 `kxed_procedure_stream_frames_total`。
pub(crate) fn frames(
    stream: BoxStream<'static, Result<WireItem, AppErr>>,
    name: &'static str,
    labels: Labels,
) -> BoxStream<'static, Result<WireItem, AppErr>> {
    stream
        .inspect(move |_| {
            metrics::counter!(
                STREAM_FRAMES,
                "name" => name,
                "transport" => labels.transport,
            )
            .increment(1);
        })
        .boxed()
}

fn outcome(failure: Option<&AppErr>) -> String {
    match failure {
        None => "ok".to_owned(),
        Some(error) => match error.code() {
            Some(code) => code.to_owned(),
            None => match error.status() {
                StatusCode::BAD_REQUEST => "bad_request",
                StatusCode::UNAUTHORIZED => "unauthorized",
                StatusCode::FORBIDDEN => "forbidden",
                StatusCode::NOT_FOUND => "not_found",
                StatusCode::CONFLICT => "conflict",
                StatusCode::TOO_MANY_REQUESTS => "too_many_requests",
                StatusCode::SERVICE_UNAVAILABLE => "service_unavailable",
                StatusCode::INTERNAL_SERVER_ERROR => "internal",
                _ => "other",
            }
            .to_owned(),
        },
    }
}
