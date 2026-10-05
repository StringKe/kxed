#![allow(dead_code)]

use kxed::prelude::*;

#[event]
struct Changed {
    id: u32,
    payload: serde_json::Value,
}

#[event]
struct Tagged {
    labels: Vec<kxed::serde_json::Map<String, kxed::serde_json::Value>>,
}

#[task(mode = "normal", output = serde_json::Value, error = String, max_input = 64, max_result = 64)]
struct Export {
    id: u32,
}

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64)]
struct Import {
    rows: Option<(u32, serde_json::Number)>,
}

#[dispatch]
async fn store(_ctx: &AppCtx, document: serde_json::Value) -> std::result::Result<(), AppErr> {
    let _ = document;
    Ok(())
}

#[dispatch]
async fn load(_ctx: &AppCtx) -> std::result::Result<Vec<serde_json::value::Value>, AppErr> {
    Ok(Vec::new())
}

struct Room;

#[resident(messages = [serde_json::Value => ()], error = String, max_call = 64, max_reply = 64)]
impl Resident for Room {}

fn main() {}
