use kxed::prelude::*;
use kxed::Result;

#[derive(Serialize, Deserialize)]
struct WordCount;

#[task]
impl NormalTask for WordCount {
    async fn run(self, _ctx: &TaskCtx) -> Result<u32> {
        Ok(0)
    }
}

fn main() {}
