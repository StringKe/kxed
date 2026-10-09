use kxed::prelude::*;

#[derive(Serialize, Deserialize)]
struct Deliver;

/// 声明 `retry = "at_least_once"` 时错误类型必须有失败分类，否则确定性错误也会被重试。
#[task(retry = "at_least_once")]
impl NormalTask for Deliver {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

fn main() {}
