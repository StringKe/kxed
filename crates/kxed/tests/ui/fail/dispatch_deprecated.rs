#![deny(deprecated)]

use kxed::prelude::*;

#[dispatch]
#[deprecated(note = "use current_call")]
async fn legacy_call(_ctx: &AppCtx, value: u32) -> std::result::Result<u32, AppErr> {
    Ok(value)
}

fn main() {
    let ctx = AppCtx::new(kxed::plugin::AppState::default());
    let _ = legacy_call(&ctx, 1);
}
