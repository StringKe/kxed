#![deny(warnings)]

use kxed::prelude::*;

/// 公开入口保留文档与弃用标记，生成代码自身不触发弃用告警。
#[dispatch]
#[deprecated(note = "use current_call")]
pub async fn legacy_call(_ctx: &AppCtx, value: u32) -> std::result::Result<u32, AppErr> {
    Ok(value)
}

/// `mut` 绑定只属于函数体，公开入口不因此触发 `unused_mut`。
#[dispatch]
pub async fn sort_items(
    _ctx: &AppCtx,
    mut items: Vec<u32>,
) -> std::result::Result<Vec<u32>, AppErr> {
    items.sort();
    Ok(items)
}

type Ctx = AppCtx;

/// 首参类型按编译器校验，别名与完整路径都可以；参数名任意。
#[dispatch]
pub async fn through_alias(context: &Ctx, value: u32) -> std::result::Result<u32, AppErr> {
    Ok(value + u32::from(context.state::<u32>().is_some()))
}

#[dispatch]
pub async fn through_path(_app: &kxed::AppCtx) -> std::result::Result<(), AppErr> {
    Ok(())
}

#[test]
fn compiles_and_runs() {
    let ctx = AppCtx::new(kxed::plugin::AppState::default());
    #[allow(deprecated)]
    let _ = legacy_call(&ctx, 1);
    let _ = sort_items(&ctx, vec![2, 1]);
    let _ = through_alias(&ctx, 1);
    let _ = through_path(&ctx);
}
