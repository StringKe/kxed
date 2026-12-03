//! `#[dispatch]` 内部生成项必须收进局部作用域并限定标准路径：
//! 同模块大小写相近的函数不撞名，且遮蔽 `Result`/`Option`/`Box` 时仍能编译。

use kxed::prelude::*;

#[allow(dead_code)]
type Result<T> = ::core::result::Result<T, ()>;
#[allow(dead_code)]
struct Box;

#[dispatch(name = "hygiene.lower")]
async fn ping(_ctx: &AppCtx, value: u32) -> ::core::result::Result<u32, AppErr> {
    ::core::result::Result::Ok(value)
}

#[allow(non_snake_case)]
#[dispatch(name = "hygiene.upper")]
async fn PING(_ctx: &AppCtx, value: u32) -> ::core::result::Result<u32, AppErr> {
    ::core::result::Result::Ok(value)
}

#[test]
fn dispatch_hygiene_compiles_with_shadowed_prelude_and_case_siblings() {
    let ctx = AppCtx::new(kxed::plugin::AppState::default());
    let _ = ping(&ctx, 1);
    let _ = PING(&ctx, 2);
}
