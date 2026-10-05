//! 按消息类型的调用面：每种消息各自的 reply 类型直达调用方，`notify` 同样按消息分派到对应的 `Handles`。

use kxed::prelude::*;
use std::time::Duration;

#[derive(Serialize, Deserialize)]
struct Say(String);

#[derive(Serialize, Deserialize)]
struct Snapshot;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct RoomSnapshot {
    lines: Vec<String>,
}

struct ChatRoom {
    lines: Vec<String>,
}

#[kxed::resident(
    namespace = "kxed.tests.typed-chat",
    messages = [Say => u64, Snapshot => RoomSnapshot],
    error = String,
    max_call = 256,
    max_reply = 1024,
    idle = "0s",
)]
impl Resident for ChatRoom {
    async fn activate(_ctx: ResidentCtx) -> Result<Self, String> {
        Ok(ChatRoom { lines: Vec::new() })
    }
}

impl Handles<Say> for ChatRoom {
    type Reply = u64;

    async fn handle(&mut self, Say(line): Say, _ctx: &ResidentCtx) -> Result<u64, String> {
        if line.is_empty() {
            return Err("empty line".to_owned());
        }
        self.lines.push(line);
        Ok(self.lines.len() as u64)
    }
}

impl Handles<Snapshot> for ChatRoom {
    type Reply = RoomSnapshot;

    async fn handle(&mut self, _: Snapshot, _ctx: &ResidentCtx) -> Result<RoomSnapshot, String> {
        Ok(RoomSnapshot {
            lines: self.lines.clone(),
        })
    }
}

#[tokio::test]
async fn each_message_returns_its_own_reply_type() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .start()
        .await
        .unwrap();
    let room = running
        .app_ctx()
        .resident::<ChatRoom>(ResidentId::new("typed-1").unwrap())
        .unwrap();

    let count: u64 = room.call(Say("hello".to_owned())).await.unwrap();
    assert_eq!(count, 1);
    room.notify(Say("world".to_owned())).await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let snapshot = loop {
        let snapshot: RoomSnapshot = room.call(Snapshot).await.unwrap();
        if snapshot.lines.len() == 2 || tokio::time::Instant::now() >= deadline {
            break snapshot;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(snapshot.lines, ["hello", "world"]);
    assert!(matches!(
        room.call(Say(String::new())).await,
        Err(ResidentCallError::Business(message)) if message == "empty line"
    ));
    running.shutdown().await.unwrap();
}
