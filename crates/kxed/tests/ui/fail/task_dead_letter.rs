use kxed::prelude::*;
// `MapTask` 与 `MapCtx` 只出现在被拒绝的声明里：引入它们只会多出一条与被测规则无关的未使用警告。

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
