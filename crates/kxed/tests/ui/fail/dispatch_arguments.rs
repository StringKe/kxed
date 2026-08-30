use kxed::prelude::*;

#[dispatch(unexpected)]
async fn compute() -> std::result::Result<(), AppErr> {
    Ok(())
}

fn main() {}
