use kxed::prelude::*;

#[event]
struct Settled {
    order: u64,
}

#[on(Settled, once, durable)]
async fn charge(_ctx: &AppCtx, _event: Settled) {}

fn main() {}
