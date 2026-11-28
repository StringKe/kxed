use super::{installed_user_push, NotificationPushed};
use kxed_core::plugin::AppState;
use kxed_core::push_spi::UserNotice;
use kxed_core::{PushError, Reject, Uid};
use kxed_runtime::event::{__event_codec, encode_event, event_json_from_parts, Event};
use serde_json::json;

fn notice() -> UserNotice {
    UserNotice {
        id: "0192f0c1".to_owned(),
        name: "invoice_paid".to_owned(),
        body: json!({ "invoice": 7, "tags": ["a", null], "amount": 12.5 }),
    }
}

/// 没有运行中的 runtime 视图时确定没有送达：relay 据此退避，不把这条通知当成已投递。
#[tokio::test]
async fn a_state_without_a_running_runtime_rejects_the_push_as_closed() {
    let pushed = installed_user_push().push(&AppState::default(), Uid::from("u1"), notice());
    assert_eq!(pushed.await, Err(PushError::Rejected(Reject::Closed)));
}

/// 跨进程推送走二进制 codec，owner 进程再转成 WebSocket JSON：任意 JSON body 经这条路径不变，信封 `kind` 是固定的 `kxed.notification`。
#[test]
fn the_frame_survives_the_binary_codec_and_keeps_its_json_envelope() {
    let notice = notice();
    let frame = NotificationPushed {
        id: notice.id.clone(),
        name: notice.name.clone(),
        body: notice.body.clone(),
    };
    let binary = encode_event(&frame, kxed_runtime::fabric::MAX_PAYLOAD).unwrap();
    let codec = __event_codec(NotificationPushed::NAME);
    let json = event_json_from_parts(&codec, &binary).unwrap();
    let envelope: serde_json::Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(
        envelope,
        json!({
            "kind": "kxed.notification",
            "body": { "id": notice.id, "name": notice.name, "body": notice.body },
        })
    );
}
