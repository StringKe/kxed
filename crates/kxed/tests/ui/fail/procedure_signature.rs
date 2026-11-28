use kxed::prelude::*;

#[query]
fn not_async(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query]
async fn generic<T>(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query]
async fn no_return(_ctx: &AppCtx) {}

#[query]
async fn tuple_pattern(_ctx: &AppCtx, (_a, _b): (u32, u32)) -> Result<u32, AppErr> {
    Ok(1)
}

struct Service;

impl Service {
    #[query]
    async fn with_self(&self, _ctx: &AppCtx) -> Result<u32, AppErr> {
        Ok(1)
    }
}

#[query]
async fn no_context() -> Result<u32, AppErr> {
    Ok(1)
}

#[query]
async fn wrong_context(_label: &String) -> Result<u32, AppErr> {
    Ok(1)
}

#[query]
async fn ctx_by_value(_ctx: AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

struct Note;

struct Found<T>(std::marker::PhantomData<T>);

#[derive(Default)]
struct Room;

#[derive(serde::Deserialize, serde::Serialize, garde::Validate, ToSchema)]
struct Visit {
    #[garde(skip)]
    room: String,
}

#[mutation(can = "update")]
async fn two_found(_ctx: &AppCtx, _first: Found<Note>, _second: Found<Note>) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(can = "update")]
async fn found_after_input(_ctx: &AppCtx, _input: Visit, _note: Found<Note>) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation]
async fn two_inputs(_ctx: &AppCtx, _first: Visit, _second: Visit) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(resident(Room, key = "room"))]
async fn resident_by_ref(_ctx: &AppCtx, _room: &Room, _input: Visit) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(resident(Room, key = "room"))]
async fn resident_by_value(_ctx: &AppCtx, _room: Room, _input: Visit) -> Result<u32, AppErr> {
    Ok(1)
}

fn main() {}
