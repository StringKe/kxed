//! socket 协议的帧。控制帧带 `type`；没有 `type` 的上行帧是业务 Event，下行的 Event 信封由 `WsExt::send` 与 topic 广播编码，不经这里。
//! 线格式的字段与限额见 `docs/reference/SPEC.md` 的 5.2 节。

use kxed_core::WsFrame;
use serde::{Deserialize, Serialize};
#[cfg(any(test, feature = "fuzz"))]
use serde_json::Map;
use serde_json::Value;

/// 与成员查询共用的 topic 名上限，超长的 topic 不进规则回调。
pub(super) const MAX_TOPIC_BYTES: usize = kxed_runtime::presence::MAX_TOPIC_NAME_BYTES;
/// 事件名上限，与 `#[event]` 的 kind 同一数字。
pub(super) const MAX_KIND_BYTES: usize = 256;
/// `ref` 是客户端生成的关联串，服务端只回显。
pub(super) const MAX_REF_BYTES: usize = 32;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Subscribe {
    pub topic: String,
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// 客户端可选携带的订阅附加载荷。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
    /// 重连后的订阅带 `resume: true`，成功的回复带 `lagged: true`。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resume: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Unsubscribe {
    pub topic: String,
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

/// 上行业务事件；`topic` 是否必需由 handler 是否声明 `Topic` 决定。
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct EventFrame {
    pub kind: String,
    #[serde(default)]
    pub body: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Request {
    Subscribe(Subscribe),
    Unsubscribe(Unsubscribe),
    Event(EventFrame),
}

/// 非法帧；合法的 `ref` 仍被取回，客户端的 request 因此立刻失败而不是等超时。
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct BadFrame {
    pub reference: Option<String>,
}

fn topic_ok(topic: &str) -> bool {
    !topic.is_empty() && topic.len() <= MAX_TOPIC_BYTES
}

fn ref_ok(reference: &Option<String>) -> bool {
    reference
        .as_ref()
        .is_none_or(|text| text.len() <= MAX_REF_BYTES)
}

impl Request {
    pub(super) fn parse(frame: &WsFrame) -> Result<Self, BadFrame> {
        let value: Value = match frame {
            WsFrame::Text(text) => serde_json::from_str(text.as_str()),
            WsFrame::Binary(bytes) => serde_json::from_slice(bytes),
        }
        .map_err(|_| BadFrame::default())?;
        Self::decode(&value).ok_or_else(|| BadFrame {
            reference: reference_of(&value),
        })
    }

    /// 先看有没有 `type` 再分流：有 `type` 只认两种控制帧，没有则是 Event。
    fn decode(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let Some(tag) = object.get("type") else {
            let event = EventFrame::deserialize(value).ok()?;
            let valid = !event.kind.is_empty()
                && event.kind.len() <= MAX_KIND_BYTES
                && event.topic.as_deref().is_none_or(topic_ok)
                && ref_ok(&event.reference);
            return valid.then_some(Self::Event(event));
        };
        match tag.as_str()? {
            "subscribe" => {
                let request = Subscribe::deserialize(value).ok()?;
                (topic_ok(&request.topic) && ref_ok(&request.reference))
                    .then_some(Self::Subscribe(request))
            }
            "unsubscribe" => {
                let request = Unsubscribe::deserialize(value).ok()?;
                (topic_ok(&request.topic) && ref_ok(&request.reference))
                    .then_some(Self::Unsubscribe(request))
            }
            _ => None,
        }
    }

    /// 解析的逆操作，只给测试与 fuzz 的「解出再编码再解回」用。
    #[cfg(any(test, feature = "fuzz"))]
    pub(super) fn encode(&self) -> Vec<u8> {
        let wire = match self {
            Self::Subscribe(request) => tagged("subscribe", request),
            Self::Unsubscribe(request) => tagged("unsubscribe", request),
            Self::Event(event) => serde_json::to_value(event).expect("an event frame encodes"),
        };
        serde_json::to_vec(&wire).expect("a parsed request re-encodes")
    }
}

#[cfg(any(test, feature = "fuzz"))]
fn tagged<T: Serialize>(tag: &str, request: &T) -> Value {
    let mut object = Map::new();
    object.insert("type".to_owned(), tag.into());
    if let Ok(Value::Object(fields)) = serde_json::to_value(request) {
        object.extend(fields);
    }
    Value::Object(object)
}

fn reference_of(value: &Value) -> Option<String> {
    let text = value.get("ref")?.as_str()?;
    (text.len() <= MAX_REF_BYTES).then(|| text.to_owned())
}

/// 下行控制帧。`reply` 与 `error` 的分工：带 `ref` 的请求一律得到 `reply`，没有 `ref` 的事件失败才发 `error`。
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Reply {
    #[serde(rename = "reply")]
    Answer {
        #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        topic: Option<String>,
        ok: bool,
        /// 重连后的订阅成功时为 `true`：重连期间的广播没有回放，客户端据此重新拉取数据。
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        lagged: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        status: Option<u16>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        body: Option<Value>,
    },
    Error {
        #[serde(skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        status: u16,
        error: String,
    },
}

impl Reply {
    pub(super) fn ok(
        reference: Option<String>,
        topic: Option<String>,
        body: Option<Value>,
    ) -> Self {
        Self::Answer {
            reference,
            topic,
            ok: true,
            lagged: false,
            status: None,
            error: None,
            body,
        }
    }

    /// 订阅成功的回复；`resume` 的订阅带 `lagged`。
    pub(super) fn joined(
        reference: Option<String>,
        topic: String,
        body: Option<Value>,
        resume: bool,
    ) -> Self {
        Self::Answer {
            reference,
            topic: Some(topic),
            ok: true,
            lagged: resume,
            status: None,
            error: None,
            body,
        }
    }

    /// 带 body 的成功回复序列化后装不进一帧时改成 500 `reply_too_large`：带 `ref` 的请求仍然恰好得到一次回复，连接保持，而不是因为发不出去被关闭。
    pub(super) fn fit(self) -> Self {
        let Self::Answer {
            ok: true,
            reference,
            topic,
            body: Some(_),
            ..
        } = &self
        else {
            return self;
        };
        if self.text().len() <= crate::protocol::MAX_WEBSOCKET_PAYLOAD {
            return self;
        }
        tracing::warn!(status = 500, "a socket reply does not fit one frame");
        Self::failed(reference.clone(), topic.clone(), 500, "reply_too_large")
    }

    pub(super) fn failed(
        reference: Option<String>,
        topic: Option<String>,
        status: u16,
        error: &str,
    ) -> Self {
        Self::Answer {
            reference,
            topic,
            ok: false,
            lagged: false,
            status: Some(status),
            error: Some(error.to_owned()),
            body: None,
        }
    }

    /// 没有 `ref` 的事件失败，客户端的 `onError` 收到它。
    pub(super) fn error(kind: Option<String>, status: u16, error: &str) -> Self {
        Self::Error {
            kind,
            status,
            error: error.to_owned(),
        }
    }

    /// 帧不合法：有可用的 `ref` 回 `reply`，否则回 `error`；连接保持打开。
    pub(super) fn bad_frame(bad: BadFrame) -> Self {
        match bad.reference {
            Some(reference) => Self::failed(Some(reference), None, 400, "bad_frame"),
            None => Self::error(None, 400, "bad_frame"),
        }
    }

    pub(super) fn text(&self) -> String {
        serde_json::to_string(self).expect("a socket reply always encodes")
    }
}

/// fuzz 入口：任意字节要么被拒，要么解出的请求重编码后解回同一个值。
#[cfg(feature = "fuzz")]
pub(crate) fn fuzz_request(data: &[u8]) -> bool {
    let frame = WsFrame::Binary(bytes::Bytes::copy_from_slice(data));
    let Ok(request) = Request::parse(&frame) else {
        return false;
    };
    let again = Request::parse(&WsFrame::Binary(request.encode().into()));
    assert_eq!(again.as_ref(), Ok(&request));
    true
}

#[cfg(test)]
mod tests;
