use kxed::{AppCtx, AppErr};
use kxed_core::command::{Command, Output};

/// `Duration` 没有 `FromStr`，命令行文本无法转成它。
#[derive(Command)]
#[command(name = "orders delay")]
struct DelayOrders {
    by: std::time::Duration,
}

impl Command for DelayOrders {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        Ok(Output::text(format!("{:?}", self.by)))
    }
}

fn main() {}
