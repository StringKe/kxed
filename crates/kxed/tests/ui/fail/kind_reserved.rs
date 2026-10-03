#![allow(dead_code)]

use kxed::prelude::*;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, kind = 0)]
struct ZeroKind;

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, kind = 31)]
struct LastReservedKind;

#[dispatch(kind = 31)]
async fn reserved_dispatch() -> std::result::Result<(), AppErr> {
    Ok(())
}

struct Room;

#[resident(call = (), reply = (), error = String, max_call = 64, max_reply = 64, kind = 5)]
impl Resident for Room {}

fn main() {}
