//! 两个真实 Fabric 进程之间的成员跟踪：并集去重、漏投修复，以及崩溃进程的成员在 membership 移出它之后离开。

use super::support::NetworkMailbox;
use super::tracking::{meta, Recorder};
use super::*;
use crate::presence::tracking::PresenceChange;
use crate::presence::PresenceMember;

const ROOM: &str = "presence.room";
const BARRIER: &str = "presence.barrier";

struct Process {
    fabric: FabricHandle,
    presence: Arc<PresenceRuntime>,
    mailbox: Arc<NetworkMailbox>,
    recorder: Arc<Recorder>,
}

fn fast_detector(mut config: FabricSettings) -> FabricSettings {
    config.detector.gossip_interval = Duration::from_millis(100);
    config
}

async fn process(config: FabricSettings) -> Process {
    let (fabric, presence, mailbox) = boot_network_presence(fast_detector(config)).await;
    let recorder = Arc::new(Recorder::default());
    assert!(presence.set_presence_listener(recorder.clone()).is_ok());
    Process {
        fabric,
        presence,
        mailbox,
        recorder,
    }
}

async fn pair() -> (Process, Process) {
    let a = process(FabricSettings::with_isolated_ephemeral_ports().unwrap()).await;
    let mut b_config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    b_config.seeds = vec![a.fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let b = process(b_config).await;
    wait_pair_ready(&a.fabric, &b.fabric).await;
    (a, b)
}

async fn wait_until(condition: impl Fn() -> bool, context: &str) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect(context);
}

fn uids(presence: &PresenceRuntime, topic: &str) -> Vec<Uid> {
    let here = presence.topic_presence(topic, 100).unwrap();
    here.members.into_iter().map(|member| member.uid).collect()
}

async fn stop(processes: [Process; 2]) {
    for process in processes {
        process.presence.shutdown().await.unwrap();
        process.fabric.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_on_both_processes_joins_once_and_leaves_with_its_last_connection() {
    let (a, b) = pair().await;
    let alice = Uid::from("alice");
    let member = PresenceMember::new(alice.clone(), meta("null"));
    let (a_conn, b_conn) = (a.presence.conns.alloc(), b.presence.conns.alloc());
    a.presence
        .track(ROOM, a_conn, alice.clone(), meta("null"))
        .unwrap();
    wait_until(
        || uids(&b.presence, ROOM) == vec![alice.clone()],
        "B never saw alice",
    )
    .await;

    // 增量按序号顺序接纳：对端看到同一进程随后跟踪的 barrier 成员，就说明它之前的变更都已应用。
    b.presence
        .track(ROOM, b_conn, alice.clone(), meta("null"))
        .unwrap();
    b.presence
        .track(BARRIER, b_conn, Uid::from("from-b"), meta("null"))
        .unwrap();
    wait_until(
        || uids(&a.presence, BARRIER).contains(&Uid::from("from-b")),
        "A never saw B's barrier",
    )
    .await;
    a.presence.untrack(ROOM, a_conn);
    a.presence
        .track(BARRIER, a_conn, Uid::from("from-a"), meta("null"))
        .unwrap();
    wait_until(
        || uids(&b.presence, BARRIER).contains(&Uid::from("from-a")),
        "B never saw A's barrier",
    )
    .await;
    // listener 在出锁后调用，副本先于回调更新，所以按回调结果等待。
    let joined = vec![PresenceChange::Joined(member.clone())];
    for process in [&a, &b] {
        wait_until(
            || process.recorder.changes(ROOM) == joined,
            "alice joined once",
        )
        .await;
        assert_eq!(uids(&process.presence, ROOM), vec![alice.clone()]);
    }

    b.presence.untrack_connection(b_conn);
    let left = vec![
        PresenceChange::Joined(member.clone()),
        PresenceChange::Left(member.clone()),
    ];
    for process in [&a, &b] {
        wait_until(
            || process.recorder.changes(ROOM) == left,
            "alice left once with her last connection",
        )
        .await;
        assert!(uids(&process.presence, ROOM).is_empty());
    }
    stop([a, b]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lost_update_is_repaired_from_the_owner_snapshot() {
    let (a, b) = pair().await;
    b.mailbox.drop_next_topic_track();
    let carol = Uid::from("carol");
    a.presence
        .track(
            ROOM,
            a.presence.conns.alloc(),
            carol.clone(),
            meta(r#"{"seat":3}"#),
        )
        .unwrap();
    wait_until(
        || b.mailbox.topic_track_dropped(),
        "the Track frame never reached B",
    )
    .await;
    // 没有后续增量时，A 的周期摘要让 B 发现缺口并索要快照。
    wait_until(
        || !b.recorder.changes(ROOM).is_empty(),
        "B never recovered carol",
    )
    .await;
    assert_eq!(uids(&b.presence, ROOM), vec![carol.clone()]);
    let member = PresenceMember::new(carol, meta(r#"{"seat":3}"#));
    assert_eq!(
        b.recorder.changes(ROOM),
        vec![PresenceChange::Joined(member.clone())]
    );
    assert_eq!(
        b.presence.topic_presence(ROOM, 1).unwrap().members,
        vec![member]
    );
    stop([a, b]).await;
}

/// 超过客户端出站队列（256 帧）的成员数：逐条投递时订阅者会丢帧，合帧后只有一帧。
const CROWD: usize = 300;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn members_of_a_crashed_process_leave_in_one_diff_once_membership_removes_it() {
    let (a, b) = pair().await;
    let crowd: Vec<Uid> = (0..CROWD)
        .map(|index| Uid::from(format!("user-{index:03}")))
        .collect();
    for uid in &crowd {
        b.presence
            .track(ROOM, b.presence.conns.alloc(), uid.clone(), meta("null"))
            .unwrap();
    }
    let crowd_on_a = || {
        let here = a.presence.topic_presence(ROOM, CROWD).unwrap();
        here.members.len() == CROWD && !here.truncated
    };
    wait_until(crowd_on_a, "A never saw the whole crowd").await;

    // emergency_stop 不撤销跟踪也不宣告 Departing，A 只能等 membership 判死。
    let b_node = b.fabric.local_id();
    b.fabric.emergency_stop();
    wait_until(
        || {
            a.recorder
                .diffs(ROOM)
                .iter()
                .any(|diff| !diff.leaves.is_empty())
        },
        "A never announced the crowd leaving",
    )
    .await;
    assert!(
        !a.fabric.live_nodes().contains(&b_node),
        "the leave follows the membership removal"
    );
    assert!(uids(&a.presence, ROOM).is_empty());
    let leaving: Vec<_> = a
        .recorder
        .diffs(ROOM)
        .into_iter()
        .filter(|diff| !diff.leaves.is_empty())
        .collect();
    assert_eq!(leaving.len(), 1, "the whole crowd leaves in one diff");
    assert!(leaving[0].joins.is_empty());
    let mut left: Vec<Uid> = leaving[0].leaves.iter().map(|m| m.uid.clone()).collect();
    left.sort_by(|x, y| x.0.cmp(&y.0));
    assert_eq!(left, crowd);
    let joined = a
        .recorder
        .changes(ROOM)
        .into_iter()
        .filter(|change| matches!(change, PresenceChange::Joined(_)));
    assert_eq!(
        joined.count(),
        CROWD,
        "every member joined exactly once before"
    );

    a.presence.shutdown().await.unwrap();
    a.fabric.shutdown().await;
    drop(b.presence);
}
