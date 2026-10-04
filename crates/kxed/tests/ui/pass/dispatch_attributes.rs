#![deny(warnings)]

use kxed::prelude::*;

/// 公开入口保留文档与弃用标记，生成代码自身不触发弃用告警。
#[dispatch]
#[deprecated(note = "use current_call")]
pub async fn legacy_call(value: u32) -> std::result::Result<u32, AppErr> {
    Ok(value)
}

/// `mut` 绑定只属于函数体，公开入口不因此触发 `unused_mut`。
#[dispatch]
pub async fn sort_items(mut items: Vec<u32>) -> std::result::Result<Vec<u32>, AppErr> {
    items.sort();
    Ok(items)
}

#[test]
fn compiles_and_runs() {
    let ctx = AppCtx::new(kxed::plugin::AppState::default());
    #[allow(deprecated)]
    let _ = legacy_call(&ctx, 1);
    let _ = sort_items(&ctx, vec![2, 1]);
}
