mod admin;
mod clock;
mod notes;
mod pages;
mod upload;

use kxed::plugins::livecell::sdui::notification_renderer;
use kxed::plugins::livecell::{LivecellLimits, LivecellPlugin, REQUIRED_CSP};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use kxed::{ConfigLoader, RuntimeConfig};
use pages::{detail, editors, events, panel, plan, users, widgets, PageA, PageB, PagePrivate};

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let _logs = kxed::logging::init()?;
    pages::SAVES.store(0, std::sync::atomic::Ordering::Release);
    let users = users::Users::seed();
    let orders = detail::Orders::seed();
    let notes = notes::Notes::seed();
    let checklist = plan::Checklist::seed();
    let plugin = LivecellPlugin::new()
        .notification_renderer(notification_renderer())
        .upload_handler(upload::handler())
        .page("/", PageA::default)?
        .page("/a", PageA::default)?
        .page("/b", || PageB)?
        .page("/private", || PagePrivate)?
        .page("/users", move || users.page())?
        .page("/detail", move || orders.page())?
        .page("/editors", editors::EditorsPage::default)?
        .page("/events", events::EventsPage::default)?
        .page("/panel", panel::PanelPage::default)?
        .page("/widgets", widgets::WidgetsPage::default)?
        .page("/plan", move || checklist.page())?;
    admin::register(&plugin.runtime(), notes)?;
    let clock = clock::ClockPlugin::new(plugin.runtime());
    let http_bind = std::env::var("KXED_EXAMPLE_HTTP_BIND")
        .unwrap_or_else(|_| "127.0.0.1:18080".to_string())
        .parse()?;
    App::new()
        .runtime_config(runtime_config()?)
        .http_bind(http_bind)
        .routes(|router| {
            router.route(
                widgets::BROKEN_IMAGE,
                get(|| async {
                    (
                        [(kxed::axum::http::header::CONTENT_TYPE, "image/png")],
                        "not an image",
                    )
                }),
            );
        })
        .plugin(SecurityPlugin::new())
        .plugin(plugin)
        .plugin(clock)
        .run()
        .await
}

/// 页面在 SecurityPlugin 的加固头下运行：CSP 取 Livecell 要求的最小策略，body 上限容得下上传合同。
/// 浏览器回归从同一个回环地址并发打开多个页面上下文，限流放宽到不会误伤这类本机流量。
fn runtime_config() -> kxed::Result<RuntimeConfig> {
    let repository = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")?
        .with_override("fabric.gossip.bind", "127.0.0.1:0")?
        .with_override("server.http.bind", "127.0.0.1:0")?
        .with_override("server.tcp.bind", "127.0.0.1:0")?
        .with_override("server.udp.bind", "127.0.0.1:0")?
        .with_override("tasks.storage.url", "sqlite::memory:")?
        .with_override("security.headers.content_security_policy", REQUIRED_CSP)?
        .with_override(
            "security.body_limit_bytes",
            LivecellLimits::default().max_upload_bytes,
        )?
        .with_override("security.rate_limit.requests_per_second", 10_000)?
        .with_override("security.rate_limit.burst", 20_000)?
        .load()?;
    RuntimeConfig::from_repository(repository)
}
