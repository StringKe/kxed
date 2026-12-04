//! 单进程的成员跟踪：uid 级的加入与离开、元数据、上限与关闭后的结论。

use super::*;
use crate::presence::tracking::{PresenceChange, MAX_PENDING_CHANGES};
use crate::presence::{
    PresenceDiff, PresenceMember, TopicMembersError, TopicPresence, TopicPresenceListener,
    MAX_PRESENCE_META_BYTES, MAX_TOPIC_NAME_BYTES, MAX_TRACKED_PRESENCES, MAX_TRACKED_UID_BYTES,
};
use parking_lot::Mutex;

/// 宿主 listener 的替身，按收到的顺序记下每一个 diff 与每一次重同步。`gate` 为真时投递任务停在下一个 diff 前。
#[derive(Default)]
pub(super) struct Recorder {
    diffs: Mutex<Vec<PresenceDiff>>,
    resyncs: Mutex<Vec<String>>,
    gate: AtomicBool,
    blocked: AtomicBool,
    settles: AtomicU64,
}

/// 哨兵成员所在的 topic，`take` 用它确认之前入队的变化都已送达。
const SETTLE: &str = "presence.settle";

impl Recorder {
    pub(super) fn diffs(&self, topic: &str) -> Vec<PresenceDiff> {
        self.diffs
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

    /// 投递任务按入队顺序交出变化：跟踪一个新的哨兵 uid 并等到它的加入送达，之前的变化就都已送达。
    async fn take(&self, presence: &PresenceRuntime) -> Vec<(String, PresenceChange)> {
        let index = self.settles.fetch_add(1, Ordering::SeqCst);
        let sentinel = Uid::from(format!("settle-{index}"));
        presence
            .track(
                SETTLE,
                presence.conns.alloc(),
                sentinel.clone(),
                meta("null"),
            )
            .unwrap();
        let arrived = || {
            self.diffs(SETTLE)
                .iter()
                .any(|diff| diff.joins.iter().any(|member| member.uid == sentinel))
        };
        tokio::time::timeout(EVENT_LIMIT, async {
            while !arrived() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the delivery task never reached the sentinel");
        std::mem::take(&mut *self.diffs.lock())
            .into_iter()
            .filter(|diff| &*diff.topic != SETTLE)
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
        while self.gate.load(Ordering::SeqCst) {
            self.blocked.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(1));
        }
        self.diffs.lock().push(diff.clone());
    }

    fn presence_resync(&self, topic: &str) {
        self.resyncs.lock().push(topic.to_owned());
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
    assert!(!presence.has_topic_presence(ROOM).unwrap());
    assert_eq!(presence.topic_presence_count(ROOM).unwrap(), 0);
    presence
        .track(ROOM, first_tab, alice.clone(), alice_meta.clone())
        .unwrap();
    assert!(presence.has_topic_presence(ROOM).unwrap());
    assert_eq!(presence.topic_presence_count(ROOM).unwrap(), 1);
    presence
        .track(ROOM, second_tab, alice.clone(), alice_meta.clone())
        .unwrap();
    assert!(presence.has_topic_presence(ROOM).unwrap());
    assert_eq!(presence.topic_presence_count(ROOM).unwrap(), 1);
    let member = PresenceMember::new(alice.clone(), alice_meta);
    assert_eq!(
        recorder.take(&presence).await,
        vec![(ROOM.to_owned(), PresenceChange::Joined(member.clone()))]
    );

    let here = presence.topic_presence(ROOM, 10).unwrap();
    assert_eq!(here.members, vec![member.clone()]);
    let name: serde_json::Value = here.members[0].meta_as().unwrap();
    assert_eq!(name["name"], "Alice");

    let bob = Uid::from("bob");
    let bob_tab = presence.conns.alloc();
    presence
        .track(ROOM, bob_tab, bob, meta(r#"{"name":"Bob"}"#))
        .unwrap();
    assert_eq!(presence.topic_presence_count(ROOM).unwrap(), 2);
    presence.untrack(ROOM, bob_tab);
    assert_eq!(presence.topic_presence_count(ROOM).unwrap(), 1);
    let _ = recorder.take(&presence).await;

    presence.untrack(ROOM, first_tab);
    assert!(
        recorder.take(&presence).await.is_empty(),
        "the second tab keeps alice in the room"
    );
    assert!(presence.has_topic_presence(ROOM).unwrap());
    assert_eq!(presence.topic_presence_count(ROOM).unwrap(), 1);
    presence.untrack_connection(second_tab);
    assert_eq!(
        recorder.take(&presence).await,
        vec![(ROOM.to_owned(), PresenceChange::Left(member))]
    );
    assert!(!presence.has_topic_presence(ROOM).unwrap());
    assert_eq!(presence.topic_presence_count(ROOM).unwrap(), 0);
    assert_eq!(
        presence.topic_presence(ROOM, 10).unwrap(),
        TopicPresence::default()
    );
    presence.untrack(ROOM, second_tab);
    assert!(
        recorder.take(&presence).await.is_empty(),
        "untracking twice is a no-op"
    );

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
    assert!(recorder.take(&presence).await.is_empty());
    assert_eq!(
        presence.topic_presence(ROOM, 0),
        Err(TopicMembersError::InvalidLimit)
    );
    assert_eq!(
        presence.topic_presence("", 1),
        Err(TopicMembersError::InvalidTopic)
    );
    assert_eq!(
        presence.has_topic_presence(""),
        Err(TopicMembersError::InvalidTopic)
    );
    assert_eq!(
        presence.topic_presence_count(""),
        Err(TopicMembersError::InvalidTopic)
    );
    assert_eq!(
        presence.has_topic_presence(&long_topic),
        Err(TopicMembersError::InvalidTopic)
    );
    assert_eq!(
        presence.topic_presence_count(&long_topic),
        Err(TopicMembersError::InvalidTopic)
    );

    presence
        .track(ROOM, conn, alice.clone(), meta("null"))
        .unwrap();
    assert!(presence.has_topic_presence(ROOM).unwrap());
    assert_eq!(presence.topic_presence_count(ROOM).unwrap(), 1);
    presence.begin_shutdown();
    assert_eq!(
        presence.track(ROOM, presence.conns.alloc(), alice, meta("null")),
        Err(Reject::Closed)
    );
    assert_eq!(
        presence.topic_presence(ROOM, 1).unwrap(),
        TopicPresence::default()
    );
    assert!(!presence.has_topic_presence(ROOM).unwrap());
    assert_eq!(presence.topic_presence_count(ROOM).unwrap(), 0);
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

/// 宿主卡住投递任务时积压持续增长：超过上限后这个 topic 的增量被丢弃，宿主改收一次重同步，此刻的全量与跟踪表一致；调用 `track` 的一方始终不替别人投递。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_backlog_over_the_limit_becomes_one_resync() {
    let (fabric, presence, recorder) = local_presence().await;
    recorder.gate.store(true, Ordering::SeqCst);
    let first = PresenceMember::new(Uid::from("first"), meta("null"));
    presence
        .track(
            ROOM,
            presence.conns.alloc(),
            first.uid.clone(),
            meta("null"),
        )
        .unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        while !recorder.blocked.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the delivery task never reached the listener");

    // 同一连接每换一个 uid 是一次离开加一次加入，循环结束时积压比上限多一条。
    let churn = presence.conns.alloc();
    let last = MAX_PENDING_CHANGES / 2;
    for index in 0..=last {
        let uid = Uid::from(format!("churn-{index}"));
        presence.track(ROOM, churn, uid, meta("null")).unwrap();
    }
    recorder.gate.store(false, Ordering::SeqCst);
    let changes = recorder.take(&presence).await;
    assert_eq!(*recorder.resyncs.lock(), vec![ROOM.to_owned()]);
    assert_eq!(
        changes,
        vec![(ROOM.to_owned(), PresenceChange::Joined(first.clone()))],
        "the dropped backlog is not replayed as diffs"
    );
    let churned = PresenceMember::new(Uid::from(format!("churn-{last}")), meta("null"));
    assert_eq!(
        presence.topic_presence(ROOM, 10).unwrap().members,
        vec![churned, first]
    );
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}
