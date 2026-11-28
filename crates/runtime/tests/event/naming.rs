//! 缺省 name 取类型名，同时是跨进程声明名与 WebSocket 信封的 `kind`，在整个二进制内必须唯一。
//! 本 binary 刻意放入两个同名 Event，所以不启动 EventPlugin；能启动的用例在 integration binary。

use kxed_runtime::event::{event, EncodedEvent, Event, EventPlugin};

mod billing {
    #[kxed_runtime::event::event]
    pub struct Notice {
        pub id: u32,
    }
}

mod chat {
    #[kxed_runtime::event::event]
    pub struct Notice {
        pub id: u32,
    }
}

#[event(name = "custom.notice")]
struct Custom {
    id: u32,
}

#[test]
fn two_events_with_the_same_type_name_fail_validation() {
    let error = EventPlugin::validate()
        .expect_err("duplicate name must be rejected")
        .to_string();
    assert_eq!(billing::Notice::NAME, "Notice");
    assert_eq!(billing::Notice::NAME, chat::Notice::NAME);
    assert!(error.contains("naming::billing::Notice"), "{error}");
    assert!(error.contains("naming::chat::Notice"), "{error}");
    assert!(error.contains("#[event(name = \"..\")]"), "{error}");
}

#[test]
fn an_explicit_name_reaches_the_websocket_envelope() {
    assert_eq!(Custom::NAME, "custom.notice");
    let json = EncodedEvent::encode(&Custom { id: 3 })
        .expect("encode")
        .websocket_json()
        .expect("json");
    let value: serde_json::Value = serde_json::from_slice(&json).expect("event JSON");
    assert_eq!(value["kind"], "custom.notice");
    assert_eq!(value["body"]["id"], 3);
}
