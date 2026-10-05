use kxed::prelude::*;

#[dispatch]
async fn price(label: &String, quantity: u32) -> std::result::Result<u32, AppErr> {
    let _ = label;
    Ok(quantity)
}

fn main() {}
