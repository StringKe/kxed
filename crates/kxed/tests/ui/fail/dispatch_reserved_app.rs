use kxed::prelude::*;

#[dispatch]
async fn price(app: u32) -> std::result::Result<u32, AppErr> {
    Ok(app)
}

fn main() {}
