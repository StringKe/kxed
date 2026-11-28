use kxed::prelude::*;

#[query(speed = "fast")]
async fn unknown_argument(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(role = [])]
async fn empty_role(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(permission = [])]
async fn empty_permission(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(can = [])]
async fn empty_can(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(path = "/orders")]
async fn path_instead_of_verb(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(roles = ["admin"])]
async fn plural_roles(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[query(auth)]
async fn redundant_auth(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

struct Room;

#[mutation(resident = "room")]
async fn resident_without_parens(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(resident(Room))]
async fn resident_without_key(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

fn main() {}
