use kxed::prelude::*;
use kxed::task::{MapCtx, MapTask};

#[derive(Serialize, Deserialize)]
struct Line;

#[task]
impl NormalTask for Line {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Import;

/// 根的错误是 `AppErr`，但被重试的是 child：child 的错误类型没有失败分类时同样拒绝编译。
#[task(retry = "at_least_once")]
impl MapTask for Import {
    type Child = Line;

    async fn map(self, _ctx: &MapCtx<Line>) -> Result<(), AppErr> {
        Ok(())
    }
}

fn main() {}
