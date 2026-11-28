use kxed::prelude::*;

#[dispatch]
async fn ping() -> std::result::Result<u32, AppErr> {
    Ok(1)
}

#[dispatch]
async fn price(quantity: u32) -> std::result::Result<u32, AppErr> {
    Ok(quantity)
}

fn main() {}
