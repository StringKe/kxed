// dispatch、task 与 resident 展开成 facade 里的 `#[dispatch]`、`#[task]` 与 `#[handles]`；只依赖 kxed-procedure 时在宏里报错。
#[kxed_runtime::procedure::query(dispatch)]
async fn compute(_ctx: &kxed_core::AppCtx) -> Result<u32, kxed_core::AppErr> {
    Ok(1)
}

fn main() {}
