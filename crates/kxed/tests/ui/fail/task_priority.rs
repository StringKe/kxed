use kxed::prelude::*;

#[derive(Serialize, Deserialize)]
struct UnknownPriority;

#[task(priority = "urgent")]
impl NormalTask for UnknownPriority {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct DuplicatePriority;

#[task(priority = "low", priority = "high")]
impl NormalTask for DuplicatePriority {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct UnknownRetry;

#[task(retry = "forever")]
impl NormalTask for UnknownRetry {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

fn main() {}
