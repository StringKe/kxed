//! `/_rpc/ws` 的线格式：上行是 `call`、`cancel` 与 `auth`，下行沿用 procedure 的 `item`、`error`、`done` 帧并带上 `corr`。

use crate::procedure::Frame;
use kxed_core::AppErr;
use serde::Deserialize;
use serde_json::{Map, Value};

/// 区分 WS 帧里省略 `input` 与显式传入 `null`。
#[derive(Debug, Default)]
pub enum FrameInput {
    #[default]
    Omitted,
    Present(Value),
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

/// 帧解不出或协程超限时的回执：没有可对应的调用，`corr` 取客户端给出的值，给不出时用 0。
pub fn encode_error(corr: u64, error: &AppErr) -> String {
    encode(corr, &Frame::Error(Box::new(error.clone())))
}
