use kxed::prelude::*;

#[derive(Serialize, Deserialize)]
struct Notice {
    value: u32,
}

fn publish(ctx: &AppCtx) {
    let _ = ctx.emit(Notice { value: 1 });
}

fn main() {}
