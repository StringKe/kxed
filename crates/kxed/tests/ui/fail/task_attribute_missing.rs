use kxed::prelude::*;

#[derive(Serialize, Deserialize)]
struct Work {
    value: u32,
}

/// 缺 `#[task]` 时报错落在 `submit` 上，不附带「去掉 .await」的建议。
async fn enqueue(ctx: &AppCtx) -> Result<(), AppErr> {
    ctx.submit(Work { value: 1 }).await?;
    Ok(())
}

fn main() {}
