use kxed::prelude::*;

#[subscription(dispatch)]
async fn feed_dispatch(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::empty()))
}

#[subscription(task)]
async fn feed_task(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::empty()))
}

#[derive(Default)]
struct Room;

#[subscription(resident(Room, key = "room"))]
async fn feed_resident(_ctx: &AppCtx, _room: &mut Room, _input: Visit) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::empty()))
}

#[derive(serde::Deserialize, serde::Serialize, garde::Validate, ToSchema)]
struct Visit {
    #[garde(skip)]
    room: String,
}

fn main() {}
