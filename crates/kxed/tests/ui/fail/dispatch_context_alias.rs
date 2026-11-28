use kxed::prelude::*;

type Ctx = AppCtx;

#[dispatch]
async fn through_alias(_ctx: &Ctx, value: u32) -> Result<u32, AppErr> {
    Ok(value)
}

fn main() {}
