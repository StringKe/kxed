use kxed::prelude::*;
// `MapTask` 与 `MapCtx` 只出现在被拒绝的声明里：引入它们只会多出一条与被测规则无关的未使用警告。

#[derive(Serialize, Deserialize)]
struct WordyRate;

#[task(rate = "60 per minute")]
impl NormalTask for WordyRate {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct NoSlots;

#[task(global_concurrency = 0)]
impl NormalTask for NoSlots {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct SpacedOrder {
    order_id: u64,
}

#[task(unique = "order: {order_id}")]
impl NormalTask for SpacedOrder {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Line;

#[task]
impl NormalTask for Line {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct ThrottledRoot;

#[task(rate = "10/s")]
impl MapTask for ThrottledRoot {
    type Child = Line;

    async fn map(self, _ctx: &MapCtx<Line>) -> Result<(), AppErr> {
        Ok(())
    }
}

fn main() {}
