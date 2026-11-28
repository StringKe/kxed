use kxed::prelude::*;

#[query(post = "/items")]
async fn query_cannot_use_post(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(get = "/items")]
async fn mutation_cannot_use_get(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(internal, get = "/items")]
async fn internal_cannot_mount_http(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(get = "/_rpc/items")]
async fn reserved_rpc_prefix(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

fn main() {}
