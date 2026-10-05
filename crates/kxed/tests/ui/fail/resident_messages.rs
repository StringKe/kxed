use kxed::prelude::*;

#[derive(Serialize, Deserialize)]
struct Ping;

#[derive(Serialize, Deserialize)]
struct Pong;

struct Room;

/// 声明的 reply 与 `Handles<Ping>::Reply` 不一致，`Pong` 没有 `Handles` 实现。
#[resident(messages = [Ping => u64, Pong => u64], error = String, max_call = 64, max_reply = 64)]
impl Resident for Room {
    async fn activate(_ctx: ResidentCtx) -> Result<Self, String> {
        Ok(Room)
    }
}

impl Handles<Ping> for Room {
    type Reply = u32;

    async fn handle(&mut self, _: Ping, _ctx: &ResidentCtx) -> Result<u32, String> {
        Ok(1)
    }
}

fn main() {}
