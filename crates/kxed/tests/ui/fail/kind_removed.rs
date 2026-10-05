#![allow(dead_code)]

use kxed::prelude::*;

#[task(output = (), max_input = 64, max_result = 64, kind = 40)]
struct PinnedTask;

#[dispatch(kind = 40)]
async fn pinned_dispatch(_ctx: &AppCtx) -> std::result::Result<(), AppErr> {
    Ok(())
}

struct Room;

#[resident(max_call = 64, max_reply = 64, kind = 40)]
impl Resident for Room {}

fn main() {}
