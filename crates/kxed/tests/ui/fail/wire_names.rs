use kxed::prelude::*;

#[event(name = "")]
struct EmptyName;

#[event(name = "a b")]
struct SpacedName;

#[event(name = "one", name = "two")]
struct DuplicateName;

#[derive(Serialize, Deserialize)]
struct EmptyTaskName;

#[task(name = "")]
impl NormalTask for EmptyTaskName {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct SpacedTaskAlias;

#[task(aliases = ["old task"])]
impl NormalTask for SpacedTaskAlias {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[dispatch(name = "dispatch id")]
async fn spaced_dispatch(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}

struct Room;

#[resident(name = "chat room")]
impl Resident for Room {}

#[derive(Serialize, Deserialize)]
struct Say;

struct Lobby;

#[resident]
impl Resident for Lobby {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Lobby)
    }
}

#[handles(name = "")]
impl Handles<Say> for Lobby {
    type Reply = ();

    async fn handle(&mut self, _: Say, _ctx: &ResidentCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

fn main() {}
