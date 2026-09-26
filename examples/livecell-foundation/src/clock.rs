use kxed::plugin::{Plugin, PluginDependencies, PluginFuture, PluginStart};
use kxed::plugins::livecell::elements::{HtmlDiv, ToHtml};
use kxed::plugins::livecell::sdui::LivecellRuntime;
use kxed::plugins::livecell::{Effect, Html, LivecellPlugin};
use std::time::Duration;

const PERIOD: Duration = Duration::from_secs(2);

/// 周期推送挂在 Plugin 的 managed task 上，drain 时随 stop token 退出，不向已关闭的 runtime 推送。
pub(crate) struct ClockPlugin {
    runtime: LivecellRuntime,
}

impl ClockPlugin {
    pub(crate) fn new(runtime: LivecellRuntime) -> Self {
        Self { runtime }
    }
}

impl Plugin for ClockPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<LivecellPlugin>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let runtime = self.runtime.clone();
            let stop = ctx.stop_token();
            ctx.spawn("livecell-clock", async move {
                let start = kxed::tokio::time::Instant::now() + PERIOD;
                let mut interval = kxed::tokio::time::interval_at(start, PERIOD);
                interval.set_missed_tick_behavior(kxed::tokio::time::MissedTickBehavior::Skip);
                let mut tick = 0_u64;
                loop {
                    kxed::tokio::select! {
                        _ = stop.cancelled() => return Ok(()),
                        _ = interval.tick() => {}
                    }
                    tick += 1;
                    if let Err(error) = runtime.push("public:clock", clock(tick)).await {
                        tracing::warn!(%error, "livecell clock push failed");
                    }
                }
            })?;
            Ok(())
        })
    }
}

fn clock(tick: u64) -> Effect {
    Effect::Morph {
        target: "clock".to_string(),
        html: HtmlDiv::new()
            .id("lc-clock")
            .data("livecell-id", "clock")
            .child(Html::text(&format!("Realtime {tick}")))
            .to_html()
            .into_string(),
    }
}
