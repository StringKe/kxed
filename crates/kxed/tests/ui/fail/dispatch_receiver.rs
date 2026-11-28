use kxed::prelude::*;

struct Service;

impl Service {
    #[dispatch]
    async fn compute(&self) -> std::result::Result<(), AppErr> {
        Ok(())
    }
}

fn main() {}
