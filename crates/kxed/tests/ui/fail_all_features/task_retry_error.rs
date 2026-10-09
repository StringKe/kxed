use kxed::prelude::*;

#[task(error = String, retry = "at_least_once")]
struct Deliver;

impl NormalTask for Deliver {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

fn main() {}
