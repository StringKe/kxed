//! channels 协议的控制帧。控制帧带 `type` 字段，广播来的 Event 是 `{"kind","body","topic"}` 信封，客户端按有无 `type` 区分。

use kxed_core::WsFrame;
use serde::{Deserialize, Serialize};

/// 与成员查询共用的 topic 名上限，超长的订阅不进规则回调。
pub(super) const MAX_TOPIC_BYTES: usize = kxed_presence::MAX_TOPIC_NAME_BYTES;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Request {
    /// 重连后的订阅带 `resume: true`，应答是 `resumed`。
    Subscribe {
        topic: String,
        #[serde(default)]
        resume: bool,
    },
    Unsubscribe {
        topic: String,
    },
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Reply {
    Subscribed {
        topic: String,
    },
    /// topic 广播没有回放缓冲，断线期间的事件已经丢失，`lagged` 恒为 true：客户端据此重新拉取数据。
    Resumed {
        topic: String,
        lagged: bool,
    },
    Denied {
        topic: String,
        status: u16,
        error: String,
    },
    Unsubscribed {
        topic: String,
    },
    /// 帧不是合法的控制帧；连接保持打开。
    Error {
        error: String,
    },
    /// 建立时的身份已登出、被撤销或过期；服务端随后关闭连接，客户端不重连。
    Unauthorized,
}

impl Request {
    pub(super) fn parse(frame: &WsFrame) -> Option<Self> {
        let request: Self = match frame {
            WsFrame::Text(text) => serde_json::from_str(text.as_str()).ok()?,
            WsFrame::Binary(bytes) => serde_json::from_slice(bytes).ok()?,
        };
        let topic = match &request {
            Self::Subscribe { topic, .. } | Self::Unsubscribe { topic } => topic,
        };
        (!topic.is_empty() && topic.len() <= MAX_TOPIC_BYTES).then_some(request)
    }
}

impl Reply {
    pub(super) fn text(&self) -> String {
        serde_json::to_string(self).expect("a channel reply always encodes")
    }
}

/// fuzz 入口：任意字节要么被拒，要么解出的请求重编码后解回同一个值。
#[cfg(feature = "fuzz")]
pub(crate) fn fuzz_request(data: &[u8]) -> bool {
    let frame = WsFrame::Binary(bytes::Bytes::copy_from_slice(data));
    let Some(request) = Request::parse(&frame) else {
        return false;
    };
    let encoded = serde_json::to_vec(&request).expect("a parsed request re-encodes");
    let again = Request::parse(&WsFrame::Binary(encoded.into()));
    assert_eq!(again.as_ref(), Some(&request));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Option<Request> {
        Request::parse(&WsFrame::Text(text.to_owned().into()))
    }

    #[test]
    fn requests_round_trip_and_resume_defaults_to_false() {
        assert_eq!(
            parse(r#"{"type":"subscribe","topic":"orders.42"}"#),
            Some(Request::Subscribe {
                topic: "orders.42".to_owned(),
                resume: false
            })
        );
        assert_eq!(
            parse(r#"{"type":"subscribe","topic":"orders.42","resume":true}"#),
            Some(Request::Subscribe {
                topic: "orders.42".to_owned(),
                resume: true
            })
        );
        assert_eq!(
            parse(r#"{"type":"unsubscribe","topic":"news"}"#),
            Some(Request::Unsubscribe {
                topic: "news".to_owned()
            })
        );
    }

    #[test]
    fn malformed_empty_and_oversized_topics_are_rejected() {
        assert_eq!(parse("not json"), None);
        assert_eq!(parse(r#"{"type":"publish","topic":"news"}"#), None);
        assert_eq!(parse(r#"{"type":"subscribe"}"#), None);
        assert_eq!(parse(r#"{"type":"subscribe","topic":""}"#), None);
        let long = "a".repeat(MAX_TOPIC_BYTES + 1);
        assert_eq!(
            parse(&format!(r#"{{"type":"subscribe","topic":"{long}"}}"#)),
            None
        );
    }

    #[test]
    fn replies_carry_a_type_tag_unlike_event_envelopes() {
        let denied = Reply::Denied {
            topic: "orders.7".to_owned(),
            status: 403,
            error: "channel_denied".to_owned(),
        };
        assert_eq!(
            denied.text(),
            r#"{"type":"denied","topic":"orders.7","status":403,"error":"channel_denied"}"#
        );
        let resumed = Reply::Resumed {
            topic: "news".to_owned(),
            lagged: true,
        };
        assert_eq!(
            resumed.text(),
            r#"{"type":"resumed","topic":"news","lagged":true}"#
        );
        assert_eq!(Reply::Unauthorized.text(), r#"{"type":"unauthorized"}"#);
    }
}
