//! LiveComponent 的最小闭环（mount、event、render），以及服务端主动推送：组件声明一条计时流，每一拍由 `on_stream` 收到。

use super::Demo;
use futures_util::stream;
use kxed::plugins::livecell::elements::{HtmlP, HtmlSpan, ToHtml};
use kxed::plugins::livecell::sdui::*;
use kxed::serde_json::json;
use kxed::tokio::time::{interval_at, Instant};
use std::time::Duration;

const FILE: &str = include_str!("livecell_counter.rs");

pub const DEMOS: &[Demo] = &[
    Demo::live("livecell/counter", FILE, || {
        ComponentBox::new(Counter::default())
    }),
    Demo::live("livecell/ticker", FILE, || {
        ComponentBox::new(Ticker::default())
    }),
];

// demo: livecell/counter
#[derive(Default)]
struct Counter {
    count: u32,
}

impl LiveComponent for Counter {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        self.count = 3;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "counter_add" => self.count += 1,
            "counter_reset" => self.count = 0,
            other => return Err(LiveError::not_found(format!("unknown event {other}"))),
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let count = HtmlSpan::new().child(Html::text(&self.count.to_string()));
        Html::fragment([
            HtmlP::new()
                .child(Html::text("计数："))
                .child(count)
                .to_html(),
            ctx.render(Button::make("加一").action("counter_add").primary()),
            ctx.render(Button::make("重置").action("counter_reset").outlined()),
        ])
    }
}
// end

// demo: livecell/ticker
#[derive(Default)]
struct Ticker {
    running: bool,
    percent: u32,
}

impl LiveComponent for Ticker {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "ticker_toggle" => self.running = !self.running,
            "ticker_reset" => (self.running, self.percent) = (false, 0),
            other => return Err(LiveError::not_found(format!("unknown event {other}"))),
        }
        Ok(())
    }

    fn streams(&self) -> Vec<StreamSpec> {
        if !self.running {
            return Vec::new();
        }
        let start = Instant::now() + Duration::from_secs(1);
        let beats = stream::unfold(
            interval_at(start, Duration::from_secs(1)),
            |mut clock| async move {
                clock.tick().await;
                Some((Ok(json!("beat")), clock))
            },
        );
        vec![StreamSpec::new("ticker_beats", beats)]
    }

    async fn on_stream(&mut self, _item: StreamItem, _ctx: &mut EventCtx<'_>) -> LiveResult {
        self.percent = (self.percent + 10).min(100);
        self.running = self.percent < 100;
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let label = if self.running { "暂停" } else { "开始" };
        Html::fragment([
            ctx.render(Progress::make(f64::from(self.percent)).label("服务端每秒推送一拍")),
            ctx.render(Button::make(label).action("ticker_toggle").primary()),
            ctx.render(Button::make("重置").action("ticker_reset").outlined()),
        ])
    }
}
// end
