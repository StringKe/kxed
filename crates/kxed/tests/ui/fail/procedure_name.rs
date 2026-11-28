use kxed::prelude::*;

#[query(name = "")]
async fn empty_name(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(name = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")]
async fn long_name(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(name = "Orders")]
async fn uppercase_start(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(name = "orders._describe")]
async fn underscore_segment(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(name = "a-b")]
async fn hyphen(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(name = "orderCreate")]
async fn camel_case(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(name = "a__b")]
async fn double_underscore(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(name = "a_1")]
async fn digit_after_underscore(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(name = "a_")]
async fn trailing_underscore(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(name = "task.status")]
async fn reserved_task(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(name = "session.refresh")]
async fn reserved_session(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(name = "upload.init")]
async fn reserved_upload(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

fn main() {}
