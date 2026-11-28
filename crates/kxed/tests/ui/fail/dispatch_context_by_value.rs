use kxed::prelude::*;

#[dispatch]
async fn price(ctx: AppCtx, quantity: u32) -> std::result::Result<u32, AppErr> {
    let _ = ctx;
    Ok(quantity)
}

#[dispatch]
async fn discount(ctx: &mut AppCtx, quantity: u32) -> std::result::Result<u32, AppErr> {
    let _ = ctx;
    Ok(quantity)
}

fn main() {}
