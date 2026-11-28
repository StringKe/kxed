use kxed::prelude::*;

#[derive(Default)]
struct Room;

struct Found<T>(std::marker::PhantomData<T>);

#[derive(serde::Deserialize, serde::Serialize, garde::Validate, ToSchema)]
struct Visit {
    #[garde(skip)]
    room: String,
}

#[mutation(resident(Room, key = "room"), can = "update")]
async fn resident_found(_ctx: &AppCtx, _room: &mut Room, _note: Found<Room>, _input: Visit) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(resident(Room, key = "room"))]
async fn resident_without_input(_ctx: &AppCtx, _room: &mut Room) -> Result<u32, AppErr> {
    Ok(1)
}

fn main() {}
