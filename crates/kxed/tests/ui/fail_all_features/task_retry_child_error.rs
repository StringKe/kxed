use kxed::prelude::*;

#[task(error = String)]
struct Line;

impl NormalTask for Line {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

/// 根缺省 `AppErr`，但被重试的是 child：child 的错误类型没有失败分类时同样拒绝编译。
#[task(child = Line, retry = "at_least_once")]
struct Import;

impl MapTask for Import {
    type Child = Line;

    async fn map(self, _ctx: &MapCtx<Line>) -> Result<(), AppErr> {
        Ok(())
    }
}

fn main() {}
