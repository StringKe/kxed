use kxed::prelude::*;

#[dispatch]
async fn price(quantity: u32) -> std::result::Result<u32, AppErr> {
    Ok(quantity)
}

async fn caller() -> std::result::Result<u32, AppErr> {
    price(3).await
}

fn main() {
    let _ = caller;
}
