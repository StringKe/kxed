use kxed::prelude::*;

#[query(can = "view")]
async fn can_alone(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(can = ["update", "view"])]
async fn can_list_alone(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

fn main() {}
