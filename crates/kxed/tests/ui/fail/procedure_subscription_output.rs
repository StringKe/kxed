use kxed::prelude::*;

#[subscription]
async fn tick(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

fn main() {}
