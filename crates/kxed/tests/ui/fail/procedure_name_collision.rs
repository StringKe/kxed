use kxed::prelude::*;

#[query]
async fn total(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

fn shadow_with_let() -> u32 {
    let total = 1u32;
    total
}

fn shadow_with_let_mut() -> u32 {
    let mut total = 1u32;
    total += 1;
    total
}

fn shadow_with_parameter(total: u32) -> u32 {
    total
}

fn shadow_with_closure_parameter() -> u32 {
    let pass = |total: u32| -> u32 { 0 };
    pass(2)
}

fn main() {}
