mod admin;
mod clock;
mod notes;
mod pages;
mod upload;

use kxed::plugins::livecell::sdui::notification_renderer;
use kxed::plugins::livecell::LivecellPlugin;
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use kxed::{ConfigLoader, RuntimeConfig};
use pages::{detail, editors, events, panel, plan, users, widgets, PageA, PageB, PagePrivate};

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    pages::SAVES.store(0, std::sync::atomic::Ordering::Release);
    let users = users::Users::seed();
    let orders = detail::Orders::seed();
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
    let notes = notes::Notes::seed().with_app(plugin.app_ctx());
    admin::register(&plugin.runtime(), notes.clone())?;
    let clock = clock::ClockPlugin::new(plugin.runtime());
    App::new()
        .runtime_config(App::exit_on_config_error(runtime_config())?)
        .provide(notes)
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

/// 配置根取编译期 crate 目录只为仓库内从任意目录启动，应用用 `RuntimeConfig::load()` 按工作目录读取。
fn runtime_config() -> kxed::Result<RuntimeConfig> {
    let repository = ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .load()?;
    RuntimeConfig::from_repository(repository)
}
