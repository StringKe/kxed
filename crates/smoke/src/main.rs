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

#[tokio::main]
async fn main() -> kxed::Result<()> {
    let mut app = App::new().routes(|r| {
        r.route("/hi", get(|| async { "hello-kxed" }));
        r.route("/pid", get(|| async { std::process::id().to_string() }));
    });
    if let Ok(phase) = std::env::var("SMOKE_STALL") {
        app = app.plugin(Stall { phase });
    }
    app.run().await
}
