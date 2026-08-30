use kxed::prelude::*;

#[dispatch]
async fn compute<T>(value: T) -> std::result::Result<T, AppErr> {
    Ok(value)
}

fn main() {}
