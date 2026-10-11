//! 应用自定义命令：离线档读配置，启动档提交 Task 或停在执行中等待停机信号。

use crate::ledger::Settle;
use crate::settings::SmokeConfig;
use kxed::prelude::*;

kxed::command_group!("smoke", "Commands of the smoke app");

/// 用 `smoke.greeting` 问候一个名字。
///
/// 离线命令：只读配置，不启动 plugin、不绑端口。
#[derive(Command)]
#[command(name = "smoke greet", offline)]
pub(crate) struct Greet {
    /// 被问候的名字
    name: String,
    /// 重复次数
    #[arg(long, short, default = 1, range = 1..=16)]
    times: u32,
    /// 全部转成大写
    #[arg(long)]
    shout: bool,
}

impl Command for Greet {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let config_failed = |error: kxed::config::ConfigError| {
            AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
        };
        let config = ctx.config::<SmokeConfig>().map_err(config_failed)?;
        let once = format!("{}, {}", config.greeting, self.name);
        let mut message = vec![once; self.times as usize].join(" ");
        if self.shout {
            message = message.to_uppercase();
        }
        Ok(Record::new()
            .field("message", message)
            .field("environment", ctx.environment().map_err(config_failed)?)
            .field("token_set", !config.token.expose_secret().is_empty())
            .into())
    }
}

/// 提交一次 `Settle`，由服务进程执行。
#[derive(Command)]
#[command(name = "smoke settle")]
pub(crate) struct SettleOrder {
    /// 订单号
    order: u64,
}

impl Command for SettleOrder {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let handle = ctx.submit(Settle { order: self.order }).await?;
        Ok(Record::new()
            .field("task_id", handle.id().to_string())
            .into())
    }
}

/// 启动后一直等待，直到收到停机信号。
///
/// 进程验证用它确认命令执行中收到 SIGINT 或 SIGTERM 时先停机再退出 130。
#[derive(Command)]
#[command(name = "smoke hold")]
pub(crate) struct Hold {}

impl Command for Hold {
    async fn run(self, _ctx: AppCtx) -> Result<Output, AppErr> {
        crate::marker("command holding");
        std::future::pending().await
    }
}
