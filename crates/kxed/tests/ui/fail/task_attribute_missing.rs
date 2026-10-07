use kxed::prelude::*;

#[derive(Serialize, Deserialize)]
struct Work {
    value: u32,
}

fn enqueue(ctx: &AppCtx) {
    let _ = ctx.submit(Work { value: 1 }, TaskOptions::default());
}

fn main() {}
