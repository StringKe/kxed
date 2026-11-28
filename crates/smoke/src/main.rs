mod commands;
mod ledger;
mod limits;
mod probe;
mod realtime;
mod settings;

use kxed::plugin::{Plugin, PluginError, PluginResult, PluginRun, PluginStop, ProcessLocalProbe};
use kxed::prelude::*;

/// 进程测试用它把启动或停机卡在一个 hook 里、在 ready 之后注入终局失败，或给出一条配置判定的失败，验证这些阶段的退出行为。
struct Stall {
    phase: String,
}

impl Plugin for Stall {
    /// `misconfigured` 是只凭构造参数就能判定的配置错误：plugin 只写判定，预检、`serve` 与启动档命令由框架给出同一结论。
    fn check_config(&self, _probe: &ProcessLocalProbe) -> PluginResult {
        if self.phase == "misconfigured" {
            return Err(
                "SMOKE_STALL=misconfigured: the smoke plugin rejects its configuration".into(),
            );
        }
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        if self.phase == "start" {
            stall("start").await;
        }
        if self.phase.starts_with("fail") {
            ctx.spawn("terminal-failure", async {
                // 首次 poll 返回 Pending 服务才算启动成功，失败落在全图 Active 之后。
                tokio::task::yield_now().await;
                Err(PluginError::message("injected terminal failure"))
            })?;
        }
        Ok(())
    }

    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        if self.phase.ends_with("drain") {
            stall("drain").await;
        }
        Ok(())
    }
}

async fn stall(phase: &str) {
    marker(&format!("{phase} stalled"));
    std::future::pending::<()>().await;
}

/// eprintln! 按格式片段分次写，测试把 stdout 与 stderr 并进同一文件时会被日志行切开；整行单次写入不会。
pub(crate) fn marker(text: &str) {
    let line = format!("kxed-smoke: {text}\n");
    let _ = std::io::Write::write_all(&mut std::io::stderr(), line.as_bytes());
}

/// 只在 `fabric-failure` feature 下编译，默认构建的 binary 没有这条注入路径。
#[cfg(feature = "fabric-failure")]
mod fabric_failure {
    use kxed::plugin::{Plugin, PluginResult, PluginRun};
    use kxed::tokio;
    use kxed_runtime::fabric::FabricHandle;
    use std::time::Duration;

    pub const ENV: &str = "SMOKE_FABRIC_FAILURE";

    pub struct InjectFabricFailure {
        pub message: String,
    }

    impl Plugin for InjectFabricFailure {
        async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
            let fabric = ctx.require_state::<FabricHandle>()?;
            let message = std::mem::take(&mut self.message);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                super::marker("injecting Fabric task failure");
                fabric.inject_task_failure(&message);
            });
            Ok(())
        }
    }
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let mut app = realtime::install(App::new())
        .provide(ledger::Ledger::default())
        .provide(limits::Limits::default())
        .cron_named(
            ledger::CRON_NAME,
            ledger::CRON_EXPRESSION,
            ledger::Settle { order: 0 },
        )
        .routes(|r| {
            r.route("/hi", get(|| async { "hello-kxed" }));
            ledger::routes(r);
            limits::routes(r);
        });
    if let Ok(phase) = std::env::var("SMOKE_STALL") {
        app = app.plugin(Stall { phase });
    }
    if std::env::var_os(probe::ENV).is_some() {
        app = app.plugin(probe::ProbePlugin);
    }
    if std::env::var_os("SMOKE_SECURITY").is_some() {
        app = app.plugin(kxed::plugins::security::SecurityPlugin::new());
    }
    #[cfg(feature = "fabric-failure")]
    if let Ok(message) = std::env::var(fabric_failure::ENV) {
        app = app.plugin(fabric_failure::InjectFabricFailure { message });
    }
    app.run().await
}
