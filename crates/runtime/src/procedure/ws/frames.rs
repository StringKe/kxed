//! `/_rpc/ws` 的线格式：上行是 `call`、`cancel` 与 `auth`，下行沿用 procedure 的 `item`、`error`、`done` 帧并带上 `corr`；调用帧带 `ack_open` 时，流开始推送前另发一帧 `open`。

use crate::procedure::{Frame, ProcedureKind};
use kxed_core::AppErr;
use serde::Deserialize;
use serde_json::{Map, Value};

/// 区分上行帧里省略 `input` 与显式传入 `null`。
#[derive(Debug, Default)]
pub enum FrameInput {
    #[default]
    Omitted,
    Present(Value),
}

impl FrameInput {
    /// 返回 `(input, input_omitted)`：省略字段时为 `(Value::Null, true)`，显式传值（含 `null`）时为 `(value, false)`。
    pub fn into_parts(self) -> (Value, bool) {
        match self {
            Self::Omitted => (Value::Null, true),
            Self::Present(value) => (value, false),
        }
    }
}

impl<'de> Deserialize<'de> for FrameInput {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self::Present)
    }
}

/// 客户端上行的一帧。`corr` 由客户端生成，服务端原样回显，不去重。
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClientFrame {
    Call {
        corr: u64,
        name: String,
        #[serde(default)]
        input: FrameInput,
        #[serde(default)]
        idempotency_key: Option<String>,
        #[serde(default)]
        api_version: Option<u32>,
        #[serde(default)]
        confirmation: Option<String>,
        /// `delivery = reliable` 的订阅重连时，客户端已经收到的最后一个序号。
        #[serde(default)]
        resume_from: Option<u64>,
        /// `delivery = reliable` 的订阅重连时，客户端持有的主题代际标识（可选）。
        #[serde(default)]
        resume_epoch: Option<String>,
        /// 请服务端在流开始推送前回一帧 `open`：只有认识它的客户端才请求，不认识新帧的客户端不受影响。
        #[serde(default)]
        ack_open: bool,
    },
    Cancel {
        corr: u64,
    },
    /// 连接级认证：浏览器无法设 `Authorization` 头时在子协议之后追加的一种方式。
    Auth {
        bearer: String,
    },
}

/// 下行一帧的 JSON 对象：`corr` 对回调用，可靠订阅的 `seq` 与 `epoch` 并列在顶层。
pub fn encode_value(corr: u64, frame: &Frame) -> Value {
    let mut body = Map::new();
    body.insert("corr".to_owned(), Value::from(corr));
    body.insert("kind".to_owned(), Value::from(frame.kind()));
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

/// 下行一帧：`corr` 让客户端把元素、错误与结束帧对回发出的调用；可靠订阅的 `seq` 与 `payload` 并列。
pub fn encode(corr: u64, frame: &Frame) -> String {
    encode_value(corr, frame).to_string()
}

/// 流已通过准入、开始推送前的回执：与 SSE 的 `X-Kxed-Kind` 同一个信息，没有过程描述的客户端据它决定断线后能否重调。
pub fn encode_open(corr: u64, kind: ProcedureKind) -> String {
    serde_json::json!({ "corr": corr, "kind": "open", "procedure_kind": kind.as_str() }).to_string()
}

/// 帧解不出或协程超限时的回执：没有可对应的调用，`corr` 取客户端给出的值，给不出时用 0。
pub fn encode_error(corr: u64, error: &AppErr) -> String {
    encode(corr, &Frame::Error(Box::new(error.clone())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    fn arb_json_value() -> impl Strategy<Value = Value> {
        prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::Bool),
            any::<i64>().prop_map(Value::from),
            "[a-zA-Z0-9 _-]{0,16}".prop_map(Value::String),
            prop::collection::vec(any::<i32>(), 0..5).prop_map(|v| json!(v)),
            prop::collection::btree_map("[a-z]{1,6}", any::<i32>(), 0..4).prop_map(|m| json!(m)),
        ]
    }

    proptest! {
        #[test]
        fn proptest_ws_frame_input_distinguishes_omitted_from_explicit_null(
            corr in any::<u64>(),
            name in "[a-z][a-z0-9_.]{1,20}",
            explicit_input in prop::option::of(arb_json_value()),
        ) {
            let mut obj = Map::new();
            obj.insert("kind".to_owned(), Value::String("call".to_owned()));
            obj.insert("corr".to_owned(), Value::from(corr));
            obj.insert("name".to_owned(), Value::String(name.clone()));
            if let Some(ref val) = explicit_input {
                obj.insert("input".to_owned(), val.clone());
            }
            let raw = Value::Object(obj).to_string();
            let frame: ClientFrame = serde_json::from_str(&raw).expect("valid call frame");
            match frame {
                ClientFrame::Call {
                    corr: got_corr,
                    name: got_name,
                    input,
                    ..
                } => {
                    prop_assert_eq!(got_corr, corr);
                    prop_assert_eq!(got_name, name);
                    match (explicit_input, input) {
                        (None, FrameInput::Omitted) => {}
                        (Some(expected), FrameInput::Present(actual)) => {
                            prop_assert_eq!(actual, expected);
                        }
                        (expected, actual) => {
                            prop_assert!(false, "expected {:?}, got {:?}", expected, actual);
                        }
                    }
                }
                other => prop_assert!(false, "expected Call frame, got {:?}", other),
            }
        }
    }
}
