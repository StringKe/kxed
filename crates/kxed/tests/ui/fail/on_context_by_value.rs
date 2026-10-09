use kxed::prelude::*;

#[event]
struct Notice;

/// 上下文按引用放在首参，事件在后。
#[on(Notice)]
async fn observe(_event: Notice, _ctx: AppCtx) {}

/// 只有 durable 订阅在 Task 里执行，首参才能写 `&TaskCtx`。
#[on(Notice)]
async fn task_context(_ctx: &TaskCtx, _event: Notice) {}

fn main() {}
