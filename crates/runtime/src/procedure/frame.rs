//! 流式 procedure 的对外帧，SSE 与 Tauri `Channel` 共用这一份编码：`item` 是一个元素，`error` 是一次失败（`AppErr` 的 JSON），`done` 表示流正常结束且无载荷。

use super::WireOutput;
use kxed_core::AppErr;
use serde_json::Value;

/// 一帧的三种形态。`Item` 带上可靠订阅的发布序号与主题代际，普通流为 0。
#[derive(Clone, Debug, PartialEq)]
pub enum Frame {
    Item {
        value: Value,
        seq: u64,
        epoch: Option<String>,
    },
    Error(Box<AppErr>),
    Done,
}

impl Frame {
    /// SSE 的 `event` 名与 IPC 帧的 `kind` 都用这三个值。
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Item { .. } => "item",
            Self::Error(_) => "error",
            Self::Done => "done",
        }
    }

    /// 帧载荷：元素是值本身，错误是 `AppErr` 响应体，`done` 没有载荷。
    pub fn payload(&self) -> Option<Value> {
        match self {
            Self::Item { value, .. } => Some(value.clone()),
            Self::Error(error) => Some(error_body(error)),
            Self::Done => None,
        }
    }

    /// 可靠订阅的发布序号；普通帧没有。
    pub fn seq(&self) -> Option<u64> {
        match self {
            Self::Item { seq, .. } if *seq > 0 => Some(*seq),
            _ => None,
        }
    }

    /// 可靠订阅的主题代际标识；普通帧或未启用代际时没有。
    pub fn epoch(&self) -> Option<&str> {
        match self {
            Self::Item {
                seq,
                epoch: Some(epoch),
                ..
            } if *seq > 0 && !epoch.is_empty() => Some(epoch.as_str()),
            _ => None,
        }
    }

    /// SSE `id:` 游标：带 `epoch` 时为 `<epoch>:<seq>`，否则保持纯数字 `<seq>`。
    pub fn cursor(&self) -> Option<String> {
        let seq = self.seq()?;
        Some(match self.epoch() {
            Some(epoch) => format!("{epoch}:{seq}"),
            None => seq.to_string(),
        })
    }
}

/// `{ "kind": .., "payload": .., "seq": .., "epoch": .. }`；`done` 不带 `payload` 键，普通帧不带 `seq`/`epoch` 键，客户端按 `kind` 分支。
pub fn encode(frame: &Frame) -> Value {
    let mut body = serde_json::Map::new();
    body.insert("kind".to_owned(), Value::String(frame.kind().to_owned()));
    if let Some(payload) = frame.payload() {
        body.insert("payload".to_owned(), payload);
    }
    if let Some(seq) = frame.seq() {
        body.insert("seq".to_owned(), Value::from(seq));
    }
    if let Some(epoch) = frame.epoch() {
        body.insert("epoch".to_owned(), Value::from(epoch));
    }
    Value::Object(body)
}

/// 与 HTTP 响应体同一个形状：`error`、`message`、`fields` 与 `violations`，由 HTTP 响应体那一份生成。
fn error_body(error: &AppErr) -> Value {
    kxed_core::__private::error_body(error)
}

/// 把一次调用的结果摊成帧序列：值是单帧 `item` 加 `done`，流是逐元素 `item` 后跟 `done` 或 `error`。
pub fn frames(output: WireOutput) -> impl futures_util::Stream<Item = Frame> {
    use futures_util::StreamExt;
    match output {
        WireOutput::Value(value) => futures_util::stream::iter([
            Frame::Item {
                value,
                seq: 0,
                epoch: None,
            },
            Frame::Done,
        ])
        .boxed(),
        WireOutput::Stream(stream) => {
            futures_util::stream::unfold(Some(stream), |state| async move {
                let mut stream = state?;
                match stream.next().await {
                    Some(Ok(item)) => Some((
                        Frame::Item {
                            value: item.value,
                            seq: item.seq,
                            epoch: item.epoch,
                        },
                        Some(stream),
                    )),
                    Some(Err(error)) => Some((Frame::Error(Box::new(error)), None)),
                    None => Some((Frame::Done, None)),
                }
            })
            .boxed()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{encode, Frame};
    use kxed_core::{AppErr, StatusCode};
    use serde_json::json;

    #[test]
    fn a_done_frame_carries_no_payload() {
        assert_eq!(encode(&Frame::Done), json!({ "kind": "done" }));
    }

    #[test]
    fn an_error_frame_carries_the_same_body_as_the_http_response() {
        let error = AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid")
            .with_code("validation_failed")
            .with_field_error("title", "too long");
        let body = encode(&Frame::Error(Box::new(error)));
        assert_eq!(body["kind"], "error");
        assert_eq!(body["payload"]["error"], "validation_failed");
        assert_eq!(body["payload"]["message"], "invalid");
        assert_eq!(body["payload"]["fields"]["title"], json!(["too long"]));
    }
}
