use kxed::prelude::*;

#[event]
struct Settled {
    order: u64,
}

#[on(Settled, every_process, durable)]
async fn charge(_ctx: &AppCtx, _event: Settled) {}

fn main() {}
