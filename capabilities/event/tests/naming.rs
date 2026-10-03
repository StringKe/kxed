//! 对外名字（WebSocket 信封的 `kind`）在整个二进制内唯一。本 binary 刻意放入两个同名 Event，
//! 所以不启动 EventPlugin；能启动的用例在 integration binary。

use kxed_event::{event, EncodedEvent, Event, EventPlugin, Events};

mod billing {
    #[kxed_event::event]
    pub struct Notice {
        pub id: u32,
    }
}

mod chat {
    #[kxed_event::event]
    pub struct Notice {
        pub id: u32,
    }
}

#[event(name = "custom.notice", identity = "naming.custom")]
struct Custom {
    id: u32,
}

#[test]
fn two_events_with_the_same_type_name_fail_validation() {
    let error = EventPlugin::validate(&Events::default())
        .expect_err("duplicate kind must be rejected")
        .to_string();
    assert_eq!(billing::Notice::KIND, chat::Notice::KIND);
    assert!(error.contains(billing::Notice::IDENTITY), "{error}");
    assert!(error.contains(chat::Notice::IDENTITY), "{error}");
    assert!(error.contains("name = "), "{error}");
}

#[test]
fn explicit_name_and_identity_reach_the_websocket_envelope() {
    assert_eq!(Custom::IDENTITY, "naming.custom");
    assert_eq!(Custom::KIND, "custom.notice");
    let json = EncodedEvent::encode(&Custom { id: 3 })
        .expect("encode")
        .websocket_json()
        .expect("json");
    let value: serde_json::Value = serde_json::from_slice(&json).expect("event JSON");
    assert_eq!(value["kind"], "custom.notice");
    assert_eq!(value["body"]["id"], 3);
}
