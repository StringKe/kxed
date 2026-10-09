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
struct MapWithDeadLetter;

#[task(dead_letter)]
impl MapTask for MapWithDeadLetter {
    type Child = Line;

    async fn map(self, _ctx: &MapCtx<Line>) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct DeadLetterWithValue;

#[task(dead_letter = true)]
impl NormalTask for DeadLetterWithValue {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct DuplicateDeadLetter;

#[task(dead_letter, dead_letter)]
impl NormalTask for DuplicateDeadLetter {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

fn main() {}
