use kxed::prelude::*;

type Ticks = Result<Streamed<u32>, AppErr>;

#[derive(Default)]
struct Room;

#[derive(serde::Deserialize, serde::Serialize, garde::Validate, ToSchema)]
struct Visit {
    #[garde(skip)]
    room: String,
}

#[query(dispatch)]
async fn alias_dispatch(_ctx: &AppCtx) -> Ticks {
    Ok(Streamed::new(futures_util::stream::empty()))
}

#[mutation(task)]
async fn alias_task(_ctx: &AppCtx) -> Ticks {
    Ok(Streamed::new(futures_util::stream::empty()))
}

#[mutation(resident(Room, key = "room"))]
async fn alias_resident(_ctx: &AppCtx, _room: &mut Room, _input: Visit) -> Ticks {
    Ok(Streamed::new(futures_util::stream::empty()))
}

fn main() {}
