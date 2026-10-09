#![allow(dead_code)]

use kxed::prelude::*;

#[derive(Serialize, Deserialize)]
struct PinnedTask;

#[task(kind = 40)]
impl NormalTask for PinnedTask {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[dispatch(kind = 40)]
async fn pinned_dispatch(_ctx: &AppCtx) -> std::result::Result<(), AppErr> {
    Ok(())
}

struct Room;

#[resident(kind = 40)]
impl Resident for Room {}

fn main() {}
