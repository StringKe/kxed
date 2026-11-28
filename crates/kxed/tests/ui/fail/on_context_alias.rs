use kxed::prelude::*;

type Ctx = AppCtx;

#[event]
struct Notice;

#[on(Notice)]
async fn through_alias(_ctx: &Ctx, _event: Notice) {}

fn main() {}
