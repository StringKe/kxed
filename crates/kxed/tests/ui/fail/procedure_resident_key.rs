use kxed::prelude::*;

#[derive(Default)]
struct Room;

#[derive(serde::Deserialize, serde::Serialize, garde::Validate, ToSchema)]
struct Visit {
    #[garde(skip)]
    room: String,
}

#[mutation(resident(Room, field = "room"))]
async fn not_key(_ctx: &AppCtx, _room: &mut Room, _input: Visit) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(resident(Room, key = "room id"))]
async fn not_a_field_name(_ctx: &AppCtx, _room: &mut Room, _input: Visit) -> Result<u32, AppErr> {
    Ok(1)
}

fn main() {}
