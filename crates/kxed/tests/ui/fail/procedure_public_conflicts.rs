use kxed::prelude::*;

#[query(public, role = "admin")]
async fn public_role(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(public, permission = ["notes.read", "notes.write"])]
async fn public_permission(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(public, can = "view")]
async fn public_can(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(public, internal)]
async fn public_internal(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

fn main() {}
