#![allow(dead_code)]

use kxed::prelude::*;

struct Room;
struct Wrapper<T>(T);

#[resident(max_call = 64, max_call = 64)]
impl Resident for Room {}

#[resident(owner = "x")]
impl Resident for Room {}

#[resident(max_call = -1)]
impl Resident for Room {}

#[resident]
impl Room {}

#[resident]
impl Clone for Room {}

#[resident]
impl<T> Resident for Wrapper<T> {}

#[resident(version = 2)]
impl Resident for Room {}

#[resident(namespace = "chat.room")]
impl Resident for Room {}

#[resident(call = (), reply = ())]
impl Resident for Room {}

#[resident]
impl Resident for Room {
    async fn handle(&mut self, call: u8, _ctx: &ResidentCtx) -> Result<u8, AppErr> {
        Ok(call)
    }
}

#[resident]
struct OnStruct;

#[resident(idle_timeout = "5m")]
impl Resident for Room {}

fn main() {}
