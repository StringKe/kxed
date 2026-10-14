use kxed::prelude::*;

#[derive(Serialize, Deserialize)]
struct SpacedTemplate {
    account_id: u64,
}

#[task(exclusive = "account: {account_id}")]
impl NormalTask for SpacedTemplate {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct UnclosedField {
    account_id: u64,
}

#[task(exclusive = "account:{account_id")]
impl NormalTask for UnclosedField {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct UnknownField {
    account_id: u64,
}

#[task(exclusive = "account:{tenant_id}")]
impl NormalTask for UnknownField {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

fn main() {}
