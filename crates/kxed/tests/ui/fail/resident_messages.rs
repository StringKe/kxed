use kxed::prelude::*;

#[derive(Serialize, Deserialize)]
struct Ping;

#[derive(Serialize, Deserialize)]
struct Pong;

struct Room;

/// `#[resident]` 拒绝未知参数 `messages`，消息类型由各 `#[handles]` impl 独立登记。
#[resident(messages = [Ping => u64])]
impl Resident for Room {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Room)
    }
}

struct Lobby;

#[resident]
impl Resident for Lobby {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Lobby)
    }
}

/// `#[handles]` 从 `type Reply` 读出 reply 类型，缺了它无法登记消息形状。
#[handles]
impl Handles<Ping> for Lobby {
    async fn handle(&mut self, _: Ping, _ctx: &ResidentCtx) -> Result<u32, AppErr> {
        Ok(1)
    }
}

/// 消息名取类型名的最后一段，带泛型参数的消息类型要显式写 `name = ".."`。
#[handles]
impl Handles<Option<Pong>> for Lobby {
    type Reply = u32;

    async fn handle(&mut self, _: Option<Pong>, _ctx: &ResidentCtx) -> Result<u32, AppErr> {
        Ok(2)
    }
}

fn main() {}
