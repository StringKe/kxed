use kxed::prelude::*;

#[query(public, dispatch)]
async fn public_dispatch(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(public, task)]
async fn public_task(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(dispatch, task)]
async fn two_positions(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(task(priority = "high"))]
async fn task_priority(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[derive(Default)]
struct Room;

#[mutation(public, resident(Room, key = "room"))]
async fn public_resident(_ctx: &AppCtx, _room: &mut Room) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(task)]
async fn query_task(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(dispatch)]
async fn stream_dispatch(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::empty()))
}

#[mutation(task)]
async fn stream_task(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::empty()))
}

#[mutation(resident(Room, key = "room"))]
async fn stream_resident(_ctx: &AppCtx, _room: &mut Room, _input: Visit) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::empty()))
}

#[derive(serde::Deserialize, serde::Serialize, garde::Validate, ToSchema)]
struct Visit {
    #[garde(skip)]
    room: String,
}

fn main() {}
