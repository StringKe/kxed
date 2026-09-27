#![allow(dead_code)]

use kxed::prelude::*;

struct Room;
struct Wrapper<T>(T);

#[resident(max_call = 64, max_reply = 64)]
impl Resident for Room {}

#[resident(call = (), reply = (), error = String)]
impl Resident for Room {}

#[resident(call = (), call = (), reply = (), error = String, max_call = 64, max_reply = 64)]
impl Resident for Room {}

#[resident(call = (), reply = (), error = String, max_call = 64, max_reply = 64, owner = "x")]
impl Resident for Room {}

#[resident(call = (), reply = (), error = String, max_call = -1, max_reply = 64)]
impl Resident for Room {}

#[resident(call = (), reply = (), error = String, max_call = 64, max_reply = 64)]
impl Room {}

#[resident(call = (), reply = (), error = String, max_call = 64, max_reply = 64)]
impl Clone for Room {}

#[resident(call = (), reply = (), error = String, max_call = 64, max_reply = 64)]
impl<T> Resident for Wrapper<T> {}

#[resident(call = (), reply = (), error = String, max_call = 64, max_reply = 64, version = 0)]
impl Resident for Room {}

fn main() {}
