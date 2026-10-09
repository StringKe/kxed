#![allow(dead_code, uncommon_codepoints)]

use kxed::prelude::*;

struct Room<T>(T);
struct Lobby;
struct 房间;

#[resident]
impl Resident for Room<Lobby> {}

#[resident]
impl Resident for 房间 {}

fn main() {}
