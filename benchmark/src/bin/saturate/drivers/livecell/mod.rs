mod client;
mod forward;
mod owner;
mod pages;
mod push;

pub(super) use forward::forwarded_push;
pub(super) use push::session_push;

use crate::run::{saturate, LoadFuture, Overflow, Plan, Report};
use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LiveError, LivecellLimits,
    LivecellPlugin, RenderContext,
};
use kxed::{App, ConfigLoader, RuntimeConfig};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// 全局表压到 512 让 60s 内有数十万次 mount 撞上限，每 session 4 个让复用 cookie 的 mount 撞 session 上限。
const MAX_PAGES: usize = 512;
const MAX_PAGES_PER_SESSION: usize = 4;

struct Tick {
    count: u64,
}

impl LiveComponent for Tick {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if event.target != pages::TICK {
                return Err(LiveError::not_found("unknown event"));
            }
            self.count += 1;
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text(&format!("tick {}", self.count))
    }
}

/// 首屏准入闸按 `X-Forwarded-For` 分桶，驱动的每个请求换一个来源，负载因此打到 page 预算而不是单一来源的限速。
/// 转发通道与附着数默认 4096，build 要求不超过 `max_pages`，随 page 上限一起压到 512。
fn behind_trusted_proxy() -> Result<RuntimeConfig, String> {
    let mut loader = ConfigLoader::testing();
    let max_pages = MAX_PAGES.to_string();
    for (path, value) in [
        ("livecell.forward.max_channels", max_pages.as_str()),
        ("livecell.forward.max_attachments", max_pages.as_str()),
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "127.0.0.1:0"),
        ("server.tcp.bind", "127.0.0.1:0"),
        ("server.udp.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
        ("livecell.forward.trusted_proxy", "forwarded_headers"),
    ] {
        loader = loader
            .with_override(path, value)
            .map_err(|error| error.to_string())?;
    }
    let repository = loader.load().map_err(|error| error.to_string())?;
    RuntimeConfig::from_repository(repository).map_err(|error| error.to_string())
}

/// 经真实 HTTP 面持续 mount 超过 `max_pages` 与 `max_pages_per_session`，同时事件、导航与 drop 让 page 表、
/// 已处理 outcome 环与 retired 环一直在周转；撤负载后清空客户端持有的 page，再 mount 并完成一次事件往返。
pub(super) async fn pages(window: Duration) -> Result<Report, String> {
    let limits = LivecellLimits {
        max_pages: MAX_PAGES,
        max_pages_per_session: MAX_PAGES_PER_SESSION,
        ..LivecellLimits::default()
    };
    let plugin = LivecellPlugin::with_config(limits)?
        .page(pages::PAGE_PATH, || Tick { count: 0 })
        .map_err(|error| error.to_string())?;
    let running = App::new()
        .runtime_config(behind_trusted_proxy()?)
        .http_bind(([127, 0, 0, 1], 0).into())
        .plugin(plugin)
        .start()
        .await
        .map_err(|error| error.to_string())?;
    let held = pages::Pages::new(running.http_addr());
    let turn = AtomicU64::new(0);
    let load = {
        let held = held.clone();
        move || -> LoadFuture {
            let held = held.clone();
            let turn = turn.fetch_add(1, Ordering::Relaxed);
            Box::pin(async move { held.step(turn).await })
        }
    };
    let probe = {
        let held = held.clone();
        async move { held.probe().await }
    };
    let plan = Plan {
        concurrency: 32,
        p99_limit: Duration::from_millis(100),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    let shutdown = running
        .shutdown()
        .await
        .map_err(|error| format!("livecell shutdown: {error}"));
    match (report, shutdown) {
        (Ok(report), Ok(())) => Ok(report),
        (Err(report), Err(shutdown)) => Err(format!("{report}; {shutdown}")),
        (Err(error), Ok(())) | (Ok(_), Err(error)) => Err(error),
    }
}
