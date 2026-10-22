//! channels 协议的控制帧。控制帧带 `type` 字段，广播来的 Event 是 `{"kind","body","topic"}` 信封，客户端按有无 `type` 区分。

use kxed_core::WsFrame;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 与成员查询共用的 topic 名上限，超长的订阅不进规则回调。
pub(super) const MAX_TOPIC_BYTES: usize = kxed_presence::MAX_TOPIC_NAME_BYTES;
/// whisper 的事件名与 Event 名同一上限。
pub(super) const MAX_WHISPER_EVENT_BYTES: usize = 256;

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
    /// 转发给同 topic 的其他连接；成功时没有应答。
    Whisper {
        topic: String,
        event: String,
        #[serde(default)]
        data: Value,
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
    /// 被拒的 whisper 带 `event`，客户端据此与订阅被拒分开，不退订。
    Denied {
        topic: String,
        status: u16,
        error: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        event: Option<String>,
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
            Self::Whisper { topic, event, .. } => {
                if event.is_empty() || event.len() > MAX_WHISPER_EVENT_BYTES {
                    return None;
                }
                topic
            }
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
    fn whisper_requests_carry_an_event_and_any_json_data() {
        assert_eq!(
            parse(r#"{"type":"whisper","topic":"chat.1","event":"typing","data":{"name":"ada"}}"#),
            Some(Request::Whisper {
                topic: "chat.1".to_owned(),
                event: "typing".to_owned(),
                data: serde_json::json!({"name": "ada"}),
            })
        );
        assert_eq!(
            parse(r#"{"type":"whisper","topic":"chat.1","event":"stopped"}"#),
            Some(Request::Whisper {
                topic: "chat.1".to_owned(),
                event: "stopped".to_owned(),
                data: Value::Null,
            })
        );
        assert_eq!(parse(r#"{"type":"whisper","topic":"chat.1"}"#), None);
        assert_eq!(
            parse(r#"{"type":"whisper","topic":"chat.1","event":""}"#),
            None
        );
        let long = "e".repeat(MAX_WHISPER_EVENT_BYTES + 1);
        assert_eq!(
            parse(&format!(
                r#"{{"type":"whisper","topic":"chat.1","event":"{long}"}}"#
            )),
            None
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
            event: None,
        };
        assert_eq!(
            denied.text(),
            r#"{"type":"denied","topic":"orders.7","status":403,"error":"channel_denied"}"#
        );
        let whisper = Reply::Denied {
            topic: "chat.1".to_owned(),
            status: 429,
            error: "rate_limited".to_owned(),
            event: Some("typing".to_owned()),
        };
        assert_eq!(
            whisper.text(),
            r#"{"type":"denied","topic":"chat.1","status":429,"error":"rate_limited","event":"typing"}"#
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
