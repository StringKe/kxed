use super::*;
use crate::connection::{ConnectionTermination, ConnectionWire, TopicSink};
use crate::outbound::{ClientFrameReceiver, ClientFrameSender};
use axum::extract::ws::Utf8Bytes;
use kxed_core::testing::EVENT_LIMIT;
use kxed_fabric::Uid;
use kxed_presence::{PresenceMember, TopicPresence};
use std::time::Duration;

fn member(id: &str, info: &str) -> PresenceMember {
    PresenceMember::new(Uid::from(id), Bytes::copy_from_slice(info.as_bytes()))
}

#[test]
fn frames_embed_the_member_info_as_json() {
    let diff = PresenceDiff::new(
        "presence.room",
        vec![member("alice", r#"{"name":"Alice"}"#)],
        vec![member("bob", "null")],
    );
    let texts: Vec<String> = diff_texts(&diff)
        .iter()
        .map(|text| text.as_str().to_owned())
        .collect();
    assert_eq!(
        texts,
        [
            r#"{"type":"presence_diff","topic":"presence.room","joins":[{"id":"alice","info":{"name":"Alice"}}],"leaves":[{"id":"bob","info":null}]}"#
        ]
    );
    let state = TopicPresence {
        members: vec![member("alice", "1"), member("bob", "2")],
        truncated: false,
    };
    let text = state_text("presence.room", &state);
    let value: serde_json::Value = serde_json::from_str(text.as_str()).unwrap();
    assert_eq!(value["type"], "presence_state");
    assert_eq!(value["members"][1]["id"], "bob");
    assert_eq!(value["members"][1]["info"], 2);
    assert_eq!(value["truncated"], false);
}

#[test]
fn a_state_larger_than_one_frame_is_cut_and_marked_truncated() {
    let info = format!("\"{}\"", "x".repeat(500));
    let members = (0..1024)
        .map(|index| member(&format!("user-{index}"), &info))
        .collect();
    let state = TopicPresence {
        members,
        truncated: false,
    };
    let text = state_text("presence.room", &state);
    assert!(text.len() <= crate::protocol::MAX_WEBSOCKET_PAYLOAD);
    let value: serde_json::Value = serde_json::from_str(text.as_str()).unwrap();
    assert_eq!(value["truncated"], true);
    assert!(!value["members"].as_array().unwrap().is_empty());
}

#[test]
fn a_diff_larger_than_one_frame_sends_every_leave_before_any_join() {
    let info = format!("\"{}\"", "x".repeat(500));
    let crowd = |prefix: &str| -> Vec<PresenceMember> {
        (0..200)
            .map(|index| member(&format!("{prefix}-{index}"), &info))
            .collect()
    };
    let diff = PresenceDiff::new("presence.room", crowd("in"), crowd("out"));
    let frames: Vec<serde_json::Value> = diff_texts(&diff)
        .iter()
        .inspect(|text| assert!(text.as_str().len() <= crate::protocol::MAX_WEBSOCKET_PAYLOAD))
        .map(|text| serde_json::from_str(text.as_str()).unwrap())
        .collect();
    assert!(frames.len() > 1);
    let ids = |side: &str| -> Vec<String> {
        let members = frames
            .iter()
            .flat_map(|frame| frame[side].as_array().unwrap());
        members
            .map(|member| member["id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(ids("leaves").len(), 200);
    assert_eq!(ids("joins").len(), 200);
    let first_join = frames
        .iter()
        .position(|frame| !frame["joins"].as_array().unwrap().is_empty());
    let last_leave = frames
        .iter()
        .rposition(|frame| !frame["leaves"].as_array().unwrap().is_empty());
    assert!(
        last_leave <= first_join,
        "a later frame never removes a member an earlier frame added"
    );
}

const ROOM: &str = "presence.room";

/// 一个订阅者加入 `ROOM`，成员表固定为 `members`。
fn subscriber(
    members: Vec<PresenceMember>,
) -> (
    PresenceFrames,
    ClientFrameSender,
    ClientFrameReceiver,
    Arc<ConnectionTermination>,
) {
    let topics = TopicFanout::new(16);
    let state = TopicPresence {
        members,
        truncated: false,
    };
    let frames =
        PresenceFrames::with_states(topics.clone(), Arc::new(move |_: &str| state.clone()));
    let termination = ConnectionTermination::new();
    let (sender, receiver) = ClientFrameSender::channel(
        Arc::new(tokio::sync::Semaphore::new(1 << 20)),
        termination.clone(),
    );
    let sink = TopicSink {
        sender: sender.clone(),
        wire: ConnectionWire::WebSocket,
        filter: Default::default(),
    };
    topics.join(ROOM, 1, sink).unwrap();
    (frames, sender, receiver, termination)
}

fn frame_type(text: &Utf8Bytes) -> String {
    let value: serde_json::Value = serde_json::from_str(text.as_str()).unwrap();
    value["type"].as_str().unwrap().to_owned()
}

/// 队列满时 diff 不丢也不断开：这条连接等到队列腾出位置后收到一帧全量，等待期间的 diff 被全量覆盖、不再单独发送。
#[tokio::test]
async fn a_subscriber_that_cannot_take_a_diff_gets_the_state_once_its_queue_drains() {
    let (frames, sender, mut receiver, termination) = subscriber(vec![member("bob", "null")]);
    let diff = PresenceDiff::new(ROOM, vec![member("bob", "null")], Vec::new());
    frames.presence_changed(&diff);
    assert_eq!(
        frame_type(&receiver.try_recv_websocket_text().unwrap()),
        "presence_diff"
    );

    let mut filler = 0;
    while sender
        .try_send_local_websocket_text(Utf8Bytes::from_static("filler"))
        .is_ok()
    {
        filler += 1;
    }
    frames.presence_changed(&diff);
    frames.presence_changed(&diff);
    for _ in 0..filler {
        assert_eq!(
            receiver.try_recv_websocket_text().unwrap().as_str(),
            "filler"
        );
    }
    let state = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            if let Ok(text) = receiver.try_recv_websocket_text() {
                break text;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the waiting subscriber never received the state");
    assert_eq!(frame_type(&state), "presence_state");
    assert!(
        receiver.try_recv_websocket_text().is_err(),
        "the diffs skipped while waiting are covered by the state"
    );
    assert!(
        !termination.is_requested(),
        "a full queue does not close the subscriber"
    );
}

/// 合计超过公平份额的 diff 不逐帧排进订阅者队列，直接改发一帧全量。
#[tokio::test]
async fn a_diff_over_the_fair_share_is_replaced_by_the_state() {
    let (frames, _sender, mut receiver, termination) = subscriber(vec![member("bob", "null")]);
    let info = format!("\"{}\"", "x".repeat(500));
    let crowd = (0..1000)
        .map(|index| member(&format!("user-{index}"), &info))
        .collect();
    frames.presence_changed(&PresenceDiff::new(ROOM, Vec::new(), crowd));
    assert_eq!(
        frame_type(&receiver.try_recv_websocket_text().unwrap()),
        "presence_state"
    );
    assert!(receiver.try_recv_websocket_text().is_err());
    frames.presence_resync(ROOM);
    assert_eq!(
        frame_type(&receiver.try_recv_websocket_text().unwrap()),
        "presence_state"
    );
    assert!(!termination.is_requested());
}

#[test]
fn only_topics_whose_first_segment_is_presence_are_presence_channels() {
    assert!(is_presence_topic("presence.room.1"));
    assert!(!is_presence_topic("presence"));
    assert!(!is_presence_topic("rooms.presence.1"));
}
