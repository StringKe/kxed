use kxed::plugin::{Plugin, PluginDrain, PluginFuture, PluginStart};
use kxed::prelude::*;

/// 进程测试用它把启动或停机卡在一个 hook 里，验证这两个阶段收到信号时的处理。
struct Stall {
    phase: String,
}

impl Plugin for Stall {
    fn start<'a>(&'a mut self, _ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            if self.phase == "start" {
                stall("start").await;
            }
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            if self.phase == "drain" {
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
