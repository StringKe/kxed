//! 多个线程同时改同一 topic 的成员：宿主 listener 不并发进入，回放出的 uid 加入与离开交替出现，最终与成员表一致。

use super::*;
use crate::presence::{PresenceDiff, TopicPresenceListener};
use parking_lot::Mutex;
use std::collections::HashSet;

const ROOM: &str = "presence.concurrent";
const SETTLE: &str = "presence.concurrent.settle";
const THREADS: usize = 8;
/// 两个线程共用一个 uid，uid 级的加入与离开由两条连接的先后决定。
const UIDS: usize = 4;
const ROUNDS: usize = 200;

/// 记下 diff，并统计进入回调时另一次回调还没退出的次数。
#[derive(Default)]
struct SerialRecorder {
    inside: AtomicBool,
    overlaps: AtomicU64,
    diffs: Mutex<Vec<PresenceDiff>>,
}

impl TopicPresenceListener for SerialRecorder {
    fn presence_changed(&self, diff: &PresenceDiff) {
        if self.inside.swap(true, Ordering::SeqCst) {
            self.overlaps.fetch_add(1, Ordering::SeqCst);
        }
        self.diffs.lock().push(diff.clone());
        std::thread::yield_now();
        self.inside.store(false, Ordering::SeqCst);
    }

    fn presence_resync(&self, topic: &str) {
        panic!("{topic} overflowed into a resync; the backlog stays below the limit");
    }
}

/// 投递任务按入队顺序交出变化：哨兵 uid 的加入送达时，之前的变化都已送达。
async fn settle(presence: &PresenceRuntime, recorder: &SerialRecorder) {
    let sentinel = Uid::from("settle");
    presence
        .track(
            SETTLE,
            presence.conns.alloc(),
            sentinel.clone(),
            Bytes::from_static(b"null"),
        )
        .unwrap();
    let arrived = || {
        recorder.diffs.lock().iter().any(|diff| {
            &*diff.topic == SETTLE && diff.joins.iter().any(|member| member.uid == sentinel)
        })
    };
    tokio::time::timeout(EVENT_LIMIT, async {
        while !arrived() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the delivery task never reached the sentinel");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_changes_reach_the_listener_serially_and_in_order() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let recorder = Arc::new(SerialRecorder::default());
    assert!(presence.set_presence_listener(recorder.clone()).is_ok());
    let runtime = tokio::runtime::Handle::current();
    tokio::task::block_in_place(|| {
        std::thread::scope(|scope| {
            for index in 0..THREADS {
                let (presence, runtime) = (&presence, &runtime);
                scope.spawn(move || {
                    let _entered = runtime.enter();
                    let uid = Uid::from(format!("user-{}", index % UIDS).as_str());
                    let conn = presence.conns.alloc();
                    for _ in 0..ROUNDS {
                        presence
                            .track(ROOM, conn, uid.clone(), Bytes::from_static(b"null"))
                            .unwrap();
                        presence.untrack(ROOM, conn);
                    }
                    presence
                        .track(ROOM, conn, uid, Bytes::from_static(b"null"))
                        .unwrap();
                });
            }
        });
    });
    settle(&presence, &recorder).await;

    assert_eq!(
        recorder.overlaps.load(Ordering::SeqCst),
        0,
        "the listener was entered while another delivery was running"
    );
    let mut present = HashSet::new();
    for diff in recorder
        .diffs
        .lock()
        .iter()
        .filter(|diff| &*diff.topic == ROOM)
    {
        for member in &diff.leaves {
            assert!(
                present.remove(&member.uid),
                "{:?} left while absent",
                member.uid
            );
        }
        for member in &diff.joins {
            assert!(
                present.insert(member.uid.clone()),
                "{:?} joined twice",
                member.uid
            );
        }
    }
    let here = presence.topic_presence(ROOM, 64).unwrap();
    let members: HashSet<Uid> = here.members.into_iter().map(|member| member.uid).collect();
    assert_eq!(members.len(), UIDS);
    assert_eq!(present, members, "replayed diffs end where the table ends");

    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}
