use kxed::prelude::*;

#[event]
struct Notice;

/// 上下文按引用放在首参，事件在后。
#[on(Notice)]
async fn observe(_event: Notice, _ctx: AppCtx) {}

/// 首参只接受 `&AppCtx`，其他引用在宏里报签名错误。
#[on(Notice)]
async fn task_context(_ctx: &TaskCtx, _event: Notice) {}

fn main() {}
