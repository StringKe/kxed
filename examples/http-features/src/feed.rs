//! 房间公告：同一个 `#[subscription]` 与 `#[mutation]` 同时暴露标准 REST/SSE 路由与 `/_rpc`，发布方用 `ctx.publish`。

use kxed::prelude::*;

/// 在线上的事件名取它的 `ToSchema` 名。
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub(crate) struct Announcement {
    pub room: String,
    pub text: String,
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct RoomInput {
    pub room: String,
}

/// 订阅一个房间的公告；同时支持 `GET /rooms/{room}/events` SSE 与 `/_rpc` / `/_rpc/ws`。
#[subscription(
    name = "rooms.watch",
    topic = "rooms.{room}",
    public,
    get = "/rooms/{room}/events"
)]
pub(crate) async fn watch(
    _ctx: &AppCtx,
    _input: RoomInput,
) -> Result<Streamed<Announcement>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct AnnounceInput {
    pub room: String,
    pub text: String,
}

/// 发布一条公告，同时支持 `POST /rooms/{room}/announce` 与 `POST /_rpc/rooms.announce`，返回投递到的连接数。
#[mutation(name = "rooms.announce", public, post = "/rooms/{room}/announce")]
pub(crate) async fn announce(ctx: &AppCtx, input: AnnounceInput) -> Result<usize, AppErr> {
    let room = input.room;
    let event = Announcement {
        room: room.clone(),
        text: input.text,
    };
    ctx.publish::<Announcement>(&room, event).await
}
