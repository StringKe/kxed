//! 应用自定义命令：离线档读配置，启动档提交 Task 或停在执行中等待停机信号；另有几条只给出一种失败结局的命令，进程验证据此核对退出码。

use crate::ledger::Settle;
use crate::settings::SmokeConfig;
use kxed::command::Record;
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
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let config = ctx.config::<SmokeConfig>()?;
        let once = format!("{}, {}", config.greeting, self.name);
        let mut message = vec![once; self.times as usize].join(" ");
        if self.shout {
            message = message.to_uppercase();
        }
        Ok(Record::new()
            .field("message", message)
            .field("environment", ctx.environment()?)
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
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let handle = ctx.submit(Settle { order: self.order }).await?;
        Ok(Record::new().field("task_id", handle.id()).into())
    }
}

/// 启动后一直等待，直到收到停机信号。
///
/// 进程验证用它确认命令执行中收到 SIGINT 或 SIGTERM 时先停机再退出 130。
#[derive(Command)]
#[command(name = "smoke hold")]
pub(crate) struct Hold {}

impl Command for Hold {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        crate::marker("command holding");
        std::future::pending().await
    }
}

/// 命令体 panic。
///
/// 进程验证用它确认 panic 由框架接住，停机后以 70 退出。
#[derive(Command)]
#[command(name = "smoke crash")]
pub(crate) struct Crash {}

impl Command for Crash {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        panic!("the smoke command gave up")
    }
}

/// 返回一个 503。
///
/// 进程验证用它确认服务不可用一类的错误以 69 退出。
#[derive(Command)]
#[command(name = "smoke refuse")]
pub(crate) struct Refuse {}

impl Command for Refuse {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        Err(AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "the smoke ledger is closed",
        ))
    }
}

/// 读一个文件并给出字节数；读不到时错误经 `?` 返回。
///
/// 进程验证用它确认命令行上看得到 `?` 带出的原因，不是一句 `internal error`。
#[derive(Command)]
#[command(name = "smoke read", offline)]
pub(crate) struct ReadFile {
    /// 文件路径
    path: String,
}

impl Command for ReadFile {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        let bytes = std::fs::read(&self.path)?;
        Ok(Record::new().field("bytes", bytes.len()).into())
    }
}

/// 报告命令进程的配置仓库里还有没有部署给出的集群身份。
///
/// 进程验证用它确认经环境变量给出的 `fabric.psk` 不进启动档命令；`token_set` 用同一读法读一个不被拿掉的键作对照。
#[derive(Command)]
#[command(name = "smoke identity")]
pub(crate) struct Identity {}

impl Command for Identity {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let repository = ctx.require_state::<kxed::config::ConfigRepository>()?;
        let set = |key: &str| {
            let value = repository.get::<Option<String>>(key);
            value.is_ok_and(|value| value.is_some_and(|value| !value.is_empty()))
        };
        Ok(Record::new()
            .field("psk_set", set("fabric.psk"))
            .field("psk_accept_set", set("fabric.psk_accept"))
            .field("token_set", set("smoke.token"))
            .into())
    }
}
