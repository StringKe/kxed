use kxed::prelude::*;

#[derive(Serialize, Deserialize)]
struct Ping;

#[derive(Serialize, Deserialize)]
struct Pong;

struct Room;

#[resident(max_call = 64, max_reply = 64)]
impl Resident for Room {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Room)
    }
}

/// 没有 `#[handles]` 的实现不会登记进消息表，编译期就拒绝。
impl Handles<Ping> for Room {
    type Reply = u32;

    async fn handle(&mut self, _: Ping, _ctx: &ResidentCtx) -> Result<u32, AppErr> {
        Ok(1)
    }
}

async fn call(room: ResidentRef<Room>) {
    // 没有 `Handles<Pong>` 的消息不能发给这个 Resident。
    let _ = room.call(Pong).await;
}

fn main() {}
