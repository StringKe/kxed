use kxed::prelude::*;
use kxed::task::{MapCtx, MapTask};

#[derive(Serialize, Deserialize)]
struct Line;

#[task]
impl NormalTask for Line {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct MapWithQueue;

#[task(queue = "reports")]
impl MapTask for MapWithQueue {
    type Child = Line;

    async fn map(self, _ctx: &MapCtx<Line>) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct InvalidQueueName;

#[task(queue = "two words")]
impl NormalTask for InvalidQueueName {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct DuplicateQueue;

#[task(queue = "a", queue = "b")]
impl NormalTask for DuplicateQueue {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

fn main() {}
