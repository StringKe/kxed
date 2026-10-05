use kxed::prelude::*;

#[event]
struct Notice;

/// 上下文按引用放在首参，事件在后。
#[on(Notice)]
async fn observe(_event: Notice, _ctx: AppCtx) {}

fn main() {}
