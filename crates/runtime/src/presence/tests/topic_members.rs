use super::*;
use crate::presence::members::{decode_reply, encode_query};
use parking_lot::Mutex;
use std::collections::HashMap;

/// 宿主侧 topic 表的替身：按 topic 记录本进程加入的 uid，含尚未摘除的 termination 连接。
#[derive(Default)]
pub(super) struct Rooms(Mutex<HashMap<String, Vec<Uid>>>);

impl Rooms {
    pub(super) fn join(&self, topic: &str, uid: &Uid) {
        self.0
            .lock()
            .entry(topic.to_owned())
            .or_default()
            .push(uid.clone());
    }
}

impl TopicMemberSource for Rooms {
    fn topic_members_local(&self, topic: &str, limit: usize) -> Vec<Uid> {
        let rooms = self.0.lock();
        let members = rooms.get(topic).map(Vec::as_slice).unwrap_or_default();
        members.iter().take(limit).cloned().collect()
    }
}

pub(super) fn uid(name: &str) -> Uid {
    Uid(Bytes::copy_from_slice(name.as_bytes()))
}

pub(super) fn bind(presence: &PresenceRuntime, uid: &Uid) -> (ConnId, mpsc::Receiver<ClientFrame>) {
    let id = presence.conns.alloc();
    let (sender, receiver) = mpsc::channel::<ClientFrame>(1);
    presence.bind_user(uid.clone(), id, sender).expect("bind");
    (id, receiver)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn members_on_every_live_process_are_merged_deduplicated_and_sorted() {
    let (a_fabric, a_presence, a_mailbox) =
        boot_network_presence(FabricSettings::with_isolated_ephemeral_ports().unwrap()).await;
    let mut b_config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, b_mailbox) = boot_network_presence(b_config).await;
    wait_pair_ready(&a_fabric, &b_fabric).await;
    let (a_rooms, b_rooms) = (Arc::new(Rooms::default()), Arc::new(Rooms::default()));
    a_mailbox.serve_topic_members(a_rooms.clone());
    b_mailbox.serve_topic_members(b_rooms.clone());

    let (carol, alice, bob) = (uid("carol"), uid("alice"), uid("bob"));
    let _a_carol = bind(&a_presence, &carol);
    let _a_alice = bind(&a_presence, &alice);
    let _b_alice = bind(&b_presence, &alice);
    let (_, b_bob_receiver) = bind(&b_presence, &bob);
    a_rooms.join("lobby", &carol);
    a_rooms.join("lobby", &alice);
    b_rooms.join("lobby", &alice);
    b_rooms.join("lobby", &bob);
    b_rooms.join("kitchen", &bob);

    // 只剩一个名额时窗口为 1，仍要问到每个对端。
    let budget = crate::presence::members::MAX_CONCURRENT_TOPIC_MEMBER_QUERIES as u32;
    let held = b_presence
        .member_queries
        .try_acquire_many(budget - 1)
        .unwrap();
    let members = b_presence
        .topic_members("lobby", b_rooms.as_ref(), 10, TOPIC_MEMBERS_DEADLINE)
        .await
        .expect("query");
    drop(held);
    assert!(members.is_complete(), "{members:?}");
    assert_eq!(
        members.uids,
        vec![alice.clone(), bob.clone(), carol.clone()]
    );

    let from_a = a_presence
        .topic_members("lobby", a_rooms.as_ref(), 2, TOPIC_MEMBERS_DEADLINE)
        .await
        .expect("query");
    assert_eq!(from_a.uids, vec![alice.clone(), bob.clone()]);
    assert!(from_a.truncated && from_a.unreachable == 0, "{from_a:?}");

    drop(b_bob_receiver);
    let after_close = a_presence
        .topic_members("lobby", a_rooms.as_ref(), 10, TOPIC_MEMBERS_DEADLINE)
        .await
        .expect("query");
    assert_eq!(
        after_close.uids,
        vec![alice, carol],
        "termination connections are offline"
    );

    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_process_that_does_not_answer_is_reported_unreachable() {
    let (a_fabric, a_presence, a_mailbox) =
        boot_network_presence(FabricSettings::with_isolated_ephemeral_ports().unwrap()).await;
    let mut b_config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, _b_mailbox) = boot_network_presence(b_config).await;
    wait_pair_ready(&a_fabric, &b_fabric).await;
    let rooms = Arc::new(Rooms::default());
    a_mailbox.serve_topic_members(rooms.clone());
    let dana = uid("dana");
    let _dana = bind(&a_presence, &dana);
    rooms.join("lobby", &dana);

    // b 的 mailbox 不回答成员查询，原样回显的 payload 不是合法应答。
    let members = a_presence
        .topic_members("lobby", rooms.as_ref(), 10, TOPIC_MEMBERS_DEADLINE)
        .await
        .expect("query");
    assert_eq!(members.uids, vec![dana]);
    assert_eq!(members.unreachable, 1);
    assert!(!members.is_complete());

    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

#[tokio::test]
async fn invalid_queries_and_a_closed_runtime_answer_without_members() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let rooms = Rooms::default();
    let erin = uid("erin");
    let _erin = bind(&presence, &erin);
    rooms.join("lobby", &erin);
    let too_long = "x".repeat(MAX_TOPIC_NAME_BYTES + 1);
    for (topic, limit, error) in [
        ("", 1, TopicMembersError::InvalidTopic),
        (too_long.as_str(), 1, TopicMembersError::InvalidTopic),
        ("lobby", 0, TopicMembersError::InvalidLimit),
        (
            "lobby",
            MAX_TOPIC_MEMBERS + 1,
            TopicMembersError::InvalidLimit,
        ),
    ] {
        let result = presence
            .topic_members(topic, &rooms, limit, TOPIC_MEMBERS_DEADLINE)
            .await;
        assert_eq!(result, Err(error));
    }
    assert!(presence.answer_topic_members(b"\xff\xff", &rooms).is_err());
    let oversized = encode_query("lobby", MAX_TOPIC_MEMBERS + 1);
    assert!(presence.answer_topic_members(&oversized, &rooms).is_err());

    let alone = presence
        .topic_members("lobby", &rooms, 5, TOPIC_MEMBERS_DEADLINE)
        .await
        .expect("query");
    assert_eq!(alone.uids, vec![erin]);
    assert!(alone.is_complete());

    presence.begin_shutdown();
    let closed = presence
        .topic_members("lobby", &rooms, 5, TOPIC_MEMBERS_DEADLINE)
        .await
        .expect("query");
    assert_eq!(closed, TopicMembers::default());
    let answer = presence
        .answer_topic_members(&encode_query("lobby", 5), &rooms)
        .expect("answer");
    assert_eq!(
        decode_reply(&answer, 5).expect("reply").uids,
        Vec::<Uid>::new()
    );
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

/// 单进程没有对端可问，查询只读本机，进程级名额被占满也不会 `Busy`，也不占名额。
#[tokio::test]
async fn a_query_without_peers_is_never_busy() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let rooms = Rooms::default();
    let gina = uid("gina");
    let _gina = bind(&presence, &gina);
    rooms.join("lobby", &gina);
    let budget = crate::presence::members::MAX_CONCURRENT_TOPIC_MEMBER_QUERIES;
    let held = presence
        .member_queries
        .try_acquire_many(budget as u32)
        .expect("every permit is free");
    let members = presence
        .topic_members("lobby", &rooms, 5, TOPIC_MEMBERS_DEADLINE)
        .await
        .expect("a query without peers takes no permit");
    assert_eq!(members.uids, vec![gina]);
    assert!(members.is_complete());
    drop(held);
    assert_eq!(presence.member_queries.available_permits(), budget);
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queries_beyond_the_in_flight_limit_are_busy_and_retryable() {
    let (a_fabric, a_presence, _a_mailbox) =
        boot_network_presence(FabricSettings::with_isolated_ephemeral_ports().unwrap()).await;
    let mut b_config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, b_mailbox) = boot_network_presence(b_config).await;
    wait_pair_ready(&a_fabric, &b_fabric).await;
    let rooms = Arc::new(Rooms::default());
    b_mailbox.serve_topic_members(rooms.clone());
    let held = a_presence
        .member_queries
        .try_acquire_many(crate::presence::members::MAX_CONCURRENT_TOPIC_MEMBER_QUERIES as u32)
        .expect("every permit is free");
    let busy = a_presence
        .topic_members("lobby", rooms.as_ref(), 5, TOPIC_MEMBERS_DEADLINE)
        .await;
    assert_eq!(busy, Err(TopicMembersError::Busy));
    let response = kxed_core::AppErr::from(TopicMembersError::Busy);
    assert_eq!(
        response.status(),
        kxed_core::StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(response.code(), Some("presence_topic_members_busy"));
    assert_eq!(
        kxed_core::CallFailure::class(&response),
        kxed_core::FailureClass::NotExecuted
    );

    drop(held);
    let members = a_presence
        .topic_members("lobby", rooms.as_ref(), 5, TOPIC_MEMBERS_DEADLINE)
        .await
        .expect("a free permit admits the retry");
    assert!(members.is_complete(), "{members:?}");
    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

#[test]
fn a_query_takes_one_ask_permit_per_peer_up_to_the_process_budget() {
    use crate::presence::members::{ask_window, MAX_CONCURRENT_TOPIC_MEMBER_QUERIES as BUDGET};
    // (对端数, 剩余名额) -> 窗口；31 个对端是 32 个成员上限下的最大值。
    for (peers, available, window) in [
        (0, BUDGET, Some(0)),
        (0, 0, Some(0)),
        (16, BUDGET, Some(16)),
        (31, BUDGET, Some(31)),
        (100, BUDGET, Some(BUDGET)),
        (31, 20, Some(20)),
        (31, 7, None),
        (3, 3, Some(3)),
        (3, 2, None),
    ] {
        assert_eq!(
            ask_window(peers, available),
            window,
            "{peers} peers, {available} free"
        );
    }
}
