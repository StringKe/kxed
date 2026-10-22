//! 订阅者的发送队列收不下 `presence_diff` 时改收一帧 `presence_state`：队列排空后读到的全量已去掉期间离开的成员，
//! 连接仍在、之后的变化照常收到 diff。

use super::{
    change, change_in, connect, get_text, join, join_topic, next_json, start, Socket, EVENT_LIMIT,
    FILLER, POLL, ROOM,
};
use futures_util::SinkExt;
use kxed::app::Running;
use kxed::prelude::*;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

/// 第二个 presence topic，只用来确认投递任务已经处理完之前的成员变化。
const BARRIER: &str = "presence.barrier";
/// 首轮填充事件的正文字节数，大到几百条就能填满内核缓冲与 1MiB 的连接队列。
const LARGE_FILLER: usize = 32 * 1024;

#[event]
pub struct PresenceFiller {
    pub text: String,
}

/// 只有旁观连接订阅 `FILLER`，它的队列收不下时广播整体被拒。从大到小填，直到 1 字节的正文也放不进去。
async fn fill(running: &Running) -> usize {
    let mut size = LARGE_FILLER;
    let mut accepted = 0;
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let filler = PresenceFiller {
                text: "x".repeat(size),
            };
            match running.broadcast(FILLER, filler).await {
                Ok(()) => accepted += 1,
                Err(_) if size == 1 => return,
                Err(_) => size /= 2,
            }
        }
    })
    .await
    .expect("the subscriber's queue never filled up");
    accepted
}

/// 投递任务串行、按发生顺序交出变化：见证连接先后收到另一个 topic 的加入与离开，说明更早入队的变化已经扇出完毕。
async fn barrier(running: &Running) {
    let mut witness = connect(running, "/ws", None).await;
    join_topic(&mut witness, BARRIER).await;
    let mut member = connect(running, "/ws", Some("29")).await;
    join_topic(&mut member, BARRIER).await;
    assert_eq!(
        next_json(&mut witness).await,
        change_in(BARRIER, "joined", "29")
    );
    member.close(None).await.expect("close");
    assert_eq!(
        next_json(&mut witness).await,
        change_in(BARRIER, "left", "29")
    );
}

async fn until_members(running: &Running, expected: &str) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while get_text(running, "/members").await != expected {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("the member table never reached the expected state");
}

async fn subscribe(socket: &mut Socket, topic: &str) {
    let frame = json!({"type": "subscribe", "topic": topic}).to_string();
    socket
        .send(Message::Text(frame.into()))
        .await
        .expect("send");
    assert_eq!(
        next_json(socket).await,
        json!({"type": "subscribed", "topic": topic})
    );
}

fn member_ids(state: &Value) -> Vec<&str> {
    state["members"]
        .as_array()
        .expect("members")
        .iter()
        .map(|member| member["id"].as_str().expect("member id"))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_subscriber_whose_queue_was_full_gets_a_state_without_the_member_that_left() {
    let running = start().await;
    let mut observer = connect(&running, "/ws", None).await;
    join(&mut observer).await;
    subscribe(&mut observer, FILLER).await;
    let mut leaving = connect(&running, "/ws", Some("21")).await;
    assert_eq!(join(&mut leaving).await, ["user:21"]);
    assert_eq!(next_json(&mut observer).await, change("joined", "21"));

    // 旁观连接从这里起不读，内核缓冲与它的发送队列先后被填满。
    let fillers = fill(&running).await;
    leaving.close(None).await.expect("close");
    until_members(&running, "").await;
    barrier(&running).await;

    for _ in 0..fillers {
        let frame = next_json(&mut observer).await;
        assert_eq!(frame["topic"], FILLER, "{frame}");
    }
    let state = next_json(&mut observer).await;
    assert_eq!(state["type"], "presence_state", "{state}");
    assert_eq!(state["topic"], ROOM, "{state}");
    assert!(
        !member_ids(&state).contains(&"user:21"),
        "the state still lists the member that left: {state}"
    );

    let mut arriving = connect(&running, "/ws", Some("22")).await;
    join(&mut arriving).await;
    assert_eq!(
        next_json(&mut observer).await,
        change("joined", "22"),
        "the subscriber stays connected and receives diffs again"
    );
    running.shutdown().await.expect("shutdown");
}
