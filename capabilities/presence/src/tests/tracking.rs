//! 单进程的成员跟踪：uid 级的加入与离开、元数据、上限与关闭后的结论。

use super::*;
use crate::tracking::PresenceChange;
use crate::{
    PresenceDiff, PresenceMember, TopicMembersError, TopicPresence, TopicPresenceListener,
    MAX_PRESENCE_META_BYTES, MAX_TOPIC_NAME_BYTES, MAX_TRACKED_PRESENCES, MAX_TRACKED_UID_BYTES,
};
use parking_lot::Mutex;

/// 宿主 listener 的替身，按收到的顺序记下每一个 diff。
#[derive(Default)]
pub(super) struct Recorder(Mutex<Vec<PresenceDiff>>);

impl Recorder {
    pub(super) fn diffs(&self, topic: &str) -> Vec<PresenceDiff> {
        self.0
            .lock()
            .iter()
            .filter(|diff| &*diff.topic == topic)
            .cloned()
            .collect()
    }

    /// 按接收方的应用顺序展开：每个 diff 先 `leaves` 后 `joins`。
    pub(super) fn changes(&self, topic: &str) -> Vec<PresenceChange> {
        self.diffs(topic).into_iter().flat_map(flatten).collect()
    }

    fn take(&self) -> Vec<(String, PresenceChange)> {
        std::mem::take(&mut *self.0.lock())
            .into_iter()
            .flat_map(|diff| {
                let topic = diff.topic.to_string();
                flatten(diff).map(move |change| (topic.clone(), change))
            })
            .collect()
    }
}

fn flatten(diff: PresenceDiff) -> impl Iterator<Item = PresenceChange> {
    let leaves = diff.leaves.into_iter().map(PresenceChange::Left);
    leaves.chain(diff.joins.into_iter().map(PresenceChange::Joined))
}

impl TopicPresenceListener for Recorder {
    fn presence_changed(&self, diff: &PresenceDiff) {
        self.0.lock().push(diff.clone());
    }
}

pub(super) fn meta(text: &'static str) -> Bytes {
    Bytes::from_static(text.as_bytes())
}

async fn local_presence() -> (FabricHandle, Arc<PresenceRuntime>, Arc<Recorder>) {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let recorder = Arc::new(Recorder::default());
    assert!(presence.set_presence_listener(recorder.clone()).is_ok());
    assert!(
        presence
            .set_presence_listener(Arc::new(Recorder::default()))
            .is_err(),
        "the first listener stays"
    );
    (fabric, presence, recorder)
}

const ROOM: &str = "presence.room";

#[tokio::test]
async fn a_uid_is_announced_once_however_many_connections_it_tracks() {
    let (fabric, presence, recorder) = local_presence().await;
    let alice = Uid::from("alice");
    let alice_meta = meta(r#"{"name":"Alice"}"#);
    let (first_tab, second_tab) = (presence.conns.alloc(), presence.conns.alloc());
    presence
        .track(ROOM, first_tab, alice.clone(), alice_meta.clone())
        .unwrap();
    presence
        .track(ROOM, second_tab, alice.clone(), alice_meta.clone())
        .unwrap();
    let member = PresenceMember::new(alice.clone(), alice_meta);
    assert_eq!(
        recorder.take(),
        vec![(ROOM.to_owned(), PresenceChange::Joined(member.clone()))]
    );

    let here = presence.topic_presence(ROOM, 10).unwrap();
    assert_eq!(here.members, vec![member.clone()]);
    let name: serde_json::Value = here.members[0].meta_as().unwrap();
    assert_eq!(name["name"], "Alice");

    presence.untrack(ROOM, first_tab);
    assert!(
        recorder.take().is_empty(),
        "the second tab keeps alice in the room"
    );
    presence.untrack_connection(second_tab);
    assert_eq!(
        recorder.take(),
        vec![(ROOM.to_owned(), PresenceChange::Left(member))]
    );
    assert_eq!(
        presence.topic_presence(ROOM, 10).unwrap(),
        TopicPresence::default()
    );
    presence.untrack(ROOM, second_tab);
    assert!(recorder.take().is_empty(), "untracking twice is a no-op");

    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[tokio::test]
async fn tracking_rejects_what_the_wire_cannot_carry_and_stops_after_close() {
    let (fabric, presence, recorder) = local_presence().await;
    let conn = presence.conns.alloc();
    let alice = Uid::from("alice");
    let long_topic = "t".repeat(MAX_TOPIC_NAME_BYTES + 1);
    let long_uid = Uid(Bytes::from(vec![b'u'; MAX_TRACKED_UID_BYTES + 1]));
    let long_meta = Bytes::from(vec![b'1'; MAX_PRESENCE_META_BYTES + 1]);
    for (topic, uid, value, reject) in [
        (ROOM, alice.clone(), meta("{"), Reject::Encode),
        (ROOM, alice.clone(), long_meta, Reject::TooLarge),
        (ROOM, long_uid, meta("null"), Reject::TooLarge),
        (ROOM, Uid::from(""), meta("null"), Reject::NoRoute),
        ("", alice.clone(), meta("null"), Reject::NoRoute),
        (
            long_topic.as_str(),
            alice.clone(),
            meta("null"),
            Reject::TooLarge,
        ),
    ] {
        assert_eq!(presence.track(topic, conn, uid, value), Err(reject));
    }
    assert!(recorder.take().is_empty());
    assert_eq!(
        presence.topic_presence(ROOM, 0),
        Err(TopicMembersError::InvalidLimit)
    );
    assert_eq!(
        presence.topic_presence("", 1),
        Err(TopicMembersError::InvalidTopic)
    );

    presence
        .track(ROOM, conn, alice.clone(), meta("null"))
        .unwrap();
    presence.begin_shutdown();
    assert_eq!(
        presence.track(ROOM, presence.conns.alloc(), alice, meta("null")),
        Err(Reject::Closed)
    );
    assert_eq!(
        presence.topic_presence(ROOM, 1).unwrap(),
        TopicPresence::default()
    );
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[tokio::test]
async fn a_process_tracks_at_most_its_entry_budget() {
    let (fabric, presence, _recorder) = local_presence().await;
    let conn = presence.conns.alloc();
    let alice = Uid::from("alice");
    for index in 0..MAX_TRACKED_PRESENCES {
        presence
            .track(&format!("room.{index}"), conn, alice.clone(), meta("null"))
            .unwrap();
    }
    assert_eq!(
        presence.track("room.extra", conn, alice.clone(), meta("null")),
        Err(Reject::Busy)
    );
    presence
        .track("room.0", conn, alice.clone(), meta("1"))
        .expect("updating a held entry does not take a new one");
    presence.untrack("room.0", conn);
    presence
        .track("room.extra", conn, alice, meta("null"))
        .expect("a freed entry admits a new one");
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}
