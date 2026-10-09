use kxed::prelude::*;

#[event]
struct CacheBust;

/// 只要上下文、不读事件的订阅同样写出事件参数。
#[on(CacheBust, every_process)]
async fn refresh(_ctx: &AppCtx) {}

fn main() {}
