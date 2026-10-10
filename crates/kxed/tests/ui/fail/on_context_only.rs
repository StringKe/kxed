use kxed::prelude::*;

#[event]
struct CacheBust;

/// 只要上下文、不读事件的订阅同样写出事件参数。
#[on(CacheBust, every_process)]
async fn refresh(_ctx: &AppCtx) {}

/// 单参数按值写上下文时同样指出事件不能省，而不是落到 rustc 的类型不匹配。
#[on(CacheBust)]
async fn by_value(_ctx: AppCtx) {}

fn main() {}
