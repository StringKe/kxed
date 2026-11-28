use kxed::prelude::*;

#[event]
struct Matched {
    value: u32,
}

/// 关键字函数名只能写成 raw identifier，宏派生的内部名必须去掉 `r#` 前缀。
#[dispatch]
async fn r#type(_ctx: &AppCtx, value: u32) -> std::result::Result<u32, AppErr> {
    Ok(value)
}

#[on(Matched)]
async fn r#match(_event: Matched) {}

async fn publish(ctx: &AppCtx) {
    let _ = ctx.emit(Matched { value: 1 }).await;
}

#[test]
fn compiles_and_runs() {
    let ctx = AppCtx::new(kxed::plugin::AppState::default());
    let _ = r#type(&ctx, 1);
    let _ = r#match;
    let _ = publish;
}
