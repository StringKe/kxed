use kxed::prelude::*;

#[query(idempotent)]
async fn listed(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(public, recent_auth = "15m")]
async fn anonymous_change(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(recent_auth = "1500ms")]
async fn fractional(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

fn main() {}
