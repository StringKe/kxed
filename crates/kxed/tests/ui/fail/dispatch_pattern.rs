use kxed::prelude::*;

#[dispatch]
async fn compute((left, right): (u32, u32)) -> std::result::Result<u32, AppErr> {
    Ok(left + right)
}

fn main() {}
