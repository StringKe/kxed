use kxed::prelude::*;
use kxed::Result;

#[dispatch]
async fn count(_ctx: &AppCtx) -> Result<u32> {
    Ok(0)
}

fn main() {}
