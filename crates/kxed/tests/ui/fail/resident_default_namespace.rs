#![allow(dead_code, uncommon_codepoints)]

use kxed::prelude::*;

struct Room<T>(T);
struct Lobby;
struct 房间;

#[resident(call = (), reply = (), error = String, max_call = 64, max_reply = 64)]
impl Resident for Room<Lobby> {}

#[resident(call = (), reply = (), error = String, max_call = 64, max_reply = 64)]
impl Resident for 房间 {}

fn main() {}
