use super::resync::States;
use super::*;
use crate::connection::{ConnectionTermination, ConnectionWire, TopicSink};
use crate::outbound::{ClientFrameReceiver, ClientFrameSender};
use axum::extract::ws::Utf8Bytes;
use kxed_fabric::Uid;
use kxed_presence::{PresenceMember, TopicPresence};

const ROOM: &str = "presence.room";
/// 每帧 1KiB 的填充，进程预算取它的整数倍，填满后一字节都不剩。
const FILLER_BYTES: usize = 1024;

fn member(id: &str) -> PresenceMember {
    PresenceMember::new(Uid::from(id), Bytes::from_static(b"null"))
}

fn fixed(members: Vec<PresenceMember>) -> States {
    let state = TopicPresence {
        members,
        truncated: false,
    };
    Arc::new(move |_: &str| state.clone())
}

struct Subscriber {
    frames: PresenceFrames,
    sender: ClientFrameSender,
    receiver: ClientFrameReceiver,
    termination: Arc<ConnectionTermination>,
}

/// 一条 WebSocket 连接订阅 `topics`，成员表由 `states` 给出，进程出站预算是 `process` 字节。
fn subscriber(states: States, process: usize, topics: &[&str]) -> Subscriber {
    let fanout = TopicFanout::new(16);
    let frames = PresenceFrames::with_states(fanout.clone(), states);
    let termination = ConnectionTermination::new();
    let budget = Arc::new(tokio::sync::Semaphore::new(process));
    let (sender, receiver) = ClientFrameSender::channel(budget, termination.clone());
    for topic in topics {
        let sink = TopicSink {
            sender: sender.clone(),
            wire: ConnectionWire::WebSocket,
            filter: Default::default(),
        };
        fanout.join(topic, 1, sink).unwrap();
    }
    Subscriber {
        frames,
        sender,
        receiver,
        termination,
    }
}

impl Subscriber {
    /// 用填充帧占满进程预算，返回填进去的帧数。
    fn fill(&self) -> usize {
        let mut fillers = 0;
        let filler = || Utf8Bytes::from("x".repeat(FILLER_BYTES));
        while self.sender.try_send_local_websocket_text(filler()).is_ok() {
            fillers += 1;
        }
        fillers
    }

    fn drain(&mut self, fillers: usize) {
        for _ in 0..fillers {
            let text = self.receiver.try_recv_websocket_text().unwrap();
            assert_eq!(text.len(), FILLER_BYTES);
        }
    }

    /// 只让出不睡眠：paused 时钟下运行时不空闲，定时器不会被自动推进，等待者只能被释放唤醒。
    async fn next_text(&mut self) -> serde_json::Value {
        for _ in 0..64 {
            if let Ok(text) = self.receiver.try_recv_websocket_text() {
                return serde_json::from_str(text.as_str()).unwrap();
            }
            tokio::task::yield_now().await;
        }
        panic!("the waiting subscriber was not woken by the released budget");
    }
}

async fn settle() {
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }
}

/// 等待者按全量的实际长度预占，进程预算远小于一个 WebSocket 帧上限也等得到；归还预算即唤醒它，时钟不前进。
#[tokio::test(start_paused = true)]
async fn a_waiting_subscriber_reserves_the_state_size_and_wakes_on_release() {
    let mut connection = subscriber(fixed(vec![member("bob")]), 4 * FILLER_BYTES, &[ROOM]);
    let fillers = connection.fill();
    assert_eq!(fillers, 4);
    connection.frames.presence_resync(ROOM);
    settle().await;

    let started = tokio::time::Instant::now();
    connection.drain(fillers);
    let state = connection.next_text().await;
    assert_eq!(state["type"], "presence_state");
    assert_eq!(state["members"][0]["id"], "bob");
    assert_eq!(
        tokio::time::Instant::now(),
        started,
        "the release woke the waiter, no timer had to fire"
    );
    assert!(connection.receiver.try_recv_websocket_text().is_err());
    assert!(!connection.termination.is_requested());
}

/// 等待者已经算好全量之后成员又变了：被跳过的 diff 不单独发送，也不会因为全量算早了而丢失。
#[tokio::test(start_paused = true)]
async fn a_member_who_joins_while_the_state_waits_is_in_the_state() {
    let members = Arc::new(parking_lot::Mutex::new(TopicPresence {
        members: vec![member("bob")],
        truncated: false,
    }));
    let current = members.clone();
    let states: States = Arc::new(move |_: &str| current.lock().clone());
    let mut connection = subscriber(states, 4 * FILLER_BYTES, &[ROOM]);
    let fillers = connection.fill();
    connection.frames.presence_resync(ROOM);
    settle().await;

    members.lock().members.push(member("carol"));
    let joined = PresenceDiff::new(ROOM, vec![member("carol")], Vec::new());
    connection.frames.presence_changed(&joined);
    connection.drain(fillers);
    let state = connection.next_text().await;
    assert_eq!(state["type"], "presence_state");
    let ids: Vec<&str> = state["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["bob", "carol"]);
    assert!(
        connection.receiver.try_recv_websocket_text().is_err(),
        "the skipped diff is covered by the state"
    );
}

/// 等待者拿到预算时成员表还在变，而且每次重算期间又变一次：重算不持有等待表的锁，最后入队的全量含全部成员。
#[tokio::test(start_paused = true)]
async fn a_state_recomputed_while_members_keep_joining_has_every_member() {
    let members = Arc::new(parking_lot::Mutex::new(TopicPresence {
        members: vec![member("bob")],
        truncated: false,
    }));
    let joining: Arc<parking_lot::Mutex<Vec<&'static str>>> = Arc::default();
    let frames: Arc<std::sync::OnceLock<(TopicFanout, super::resync::Resync)>> = Arc::default();
    let states: States = {
        let (members, joining, frames) = (members.clone(), joining.clone(), frames.clone());
        Arc::new(move |topic: &str| {
            let state = members.lock().clone();
            let next = joining.lock().pop();
            if let (Some(id), Some((fanout, resync))) = (next, frames.get()) {
                members.lock().members.push(member(id));
                let diff = PresenceDiff::new(topic, vec![member(id)], Vec::new());
                let texts = diff_texts(&diff);
                resync.fan_out(
                    &Arc::from(topic),
                    &fanout.snapshot(topic),
                    Some(texts.as_slice()),
                );
            }
            state
        })
    };
    let mut connection = subscriber(states, 4 * FILLER_BYTES, &[ROOM]);
    let handles = (
        connection.frames.topics.clone(),
        connection.frames.resync.clone(),
    );
    assert!(frames.set(handles).is_ok());
    let fillers = connection.fill();
    connection.frames.presence_resync(ROOM);
    settle().await;

    members.lock().members.push(member("carol"));
    let joined = PresenceDiff::new(ROOM, vec![member("carol")], Vec::new());
    connection.frames.presence_changed(&joined);
    joining.lock().extend(["erin", "dave"]);
    connection.drain(fillers);
    let state = connection.next_text().await;
    assert_eq!(state["type"], "presence_state");
    let ids: Vec<&str> = state["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["bob", "carol", "dave", "erin"]);
    assert!(joining.lock().is_empty());
    assert!(
        connection.receiver.try_recv_websocket_text().is_err(),
        "every skipped diff is covered by the state"
    );
    assert!(!connection.termination.is_requested());
}

/// 一条连接的多个 topic 同时转入等待：每个 topic 各补一帧全量，连接不被关闭。
#[tokio::test(start_paused = true)]
async fn every_waiting_topic_of_one_connection_gets_its_own_state() {
    let topics = ["presence.a", "presence.b", "presence.c"];
    let mut connection = subscriber(fixed(vec![member("bob")]), 4 * FILLER_BYTES, &topics);
    let fillers = connection.fill();
    for topic in topics {
        connection.frames.presence_resync(topic);
    }
    settle().await;

    connection.drain(fillers);
    let mut received = Vec::new();
    for _ in topics {
        let state = connection.next_text().await;
        assert_eq!(state["type"], "presence_state");
        received.push(state["topic"].as_str().unwrap().to_owned());
    }
    received.sort();
    assert_eq!(received, topics);
    assert!(connection.receiver.try_recv_websocket_text().is_err());
    assert!(!connection.termination.is_requested());
}
