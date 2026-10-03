use kxed::plugin::{Plugin, PluginDrain, PluginError, PluginFuture, PluginStart};
use kxed::prelude::*;

/// 进程测试用它把启动或停机卡在一个 hook 里，或在 ready 之后注入终局失败，验证这些阶段的退出行为。
struct Stall {
    phase: String,
}

impl Plugin for Stall {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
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
        })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            if self.phase.ends_with("drain") {
                stall("drain").await;
            }
            Ok(())
        })
    }
}

async fn stall(phase: &str) {
    eprintln!("kxed-smoke: {phase} stalled");
    std::future::pending::<()>().await;
}

/// 只在 `fabric-failure` feature 下编译，默认构建的 binary 没有这条注入路径。
#[cfg(feature = "fabric-failure")]
mod fabric_failure {
    use kxed::plugin::{Plugin, PluginFuture, PluginReady};
    use kxed_fabric::FabricHandle;
    use std::time::Duration;

    pub const ENV: &str = "SMOKE_FABRIC_FAILURE";

    pub struct InjectFabricFailure {
        pub message: String,
    }

    impl Plugin for InjectFabricFailure {
        fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
            Box::pin(async move {
                let fabric = ctx.require_state::<FabricHandle>()?;
                let message = std::mem::take(&mut self.message);
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    eprintln!("kxed-smoke: injecting Fabric task failure");
                    fabric.inject_task_failure(&message);
                });
                Ok(())
            })
        }
    }
}

#[tokio::main]
async fn main() -> kxed::Result<()> {
    let mut app = App::new().routes(|r| {
        r.route("/hi", get(|| async { "hello-kxed" }));
        r.route("/pid", get(|| async { std::process::id().to_string() }));
    });
    if let Ok(phase) = std::env::var("SMOKE_STALL") {
        app = app.plugin(Stall { phase });
    }
    #[cfg(feature = "fabric-failure")]
    if let Ok(message) = std::env::var(fabric_failure::ENV) {
        app = app.plugin(fabric_failure::InjectFabricFailure { message });
    }
    app.run().await
}
