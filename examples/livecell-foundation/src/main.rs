mod admin;
mod clock;
mod notes;
mod pages;
mod upload;

use kxed::plugins::livecell::LivecellPlugin;
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use pages::{
    components, detail, editors, events, overlays, panel, plan, sizes, users, widgets, PageA,
    PageB, PagePrivate,
};

#[kxed::main]
async fn main() -> kxed::Result<()> {
    pages::SAVES.store(0, std::sync::atomic::Ordering::Release);
    let users = users::Users::seed();
    let orders = detail::Orders::seed();
    let checklist = plan::Checklist::seed();
    let plugin = LivecellPlugin::new();
    let app = plugin.app_ctx();
    let plugin = plugin
        .with_upload_handler(upload::handler())
        .page("/", PageA::default)?
        .page("/a", PageA::default)?
        .page("/b", move || PageB::new(app.clone()))?
        .page("/private", || PagePrivate)?
        .page("/users", move || users.page())?
        .page("/detail", move || orders.page())?
        .page("/editors", editors::EditorsPage::default)?
        .page("/events", events::EventsPage::default)?
        .page("/panel", panel::PanelPage::default)?
        .page("/widgets", widgets::WidgetsPage::default)?
        .page("/components", components::ComponentsPage::default)?
        .page("/overlays", overlays::OverlaysPage::default)?
        .page("/sizes", sizes::SizesPage::default)?
        .page("/plan", move || checklist.page())?;
    let notes = notes::Notes::seed().with_app(plugin.app_ctx());
    admin::register(&plugin.runtime(), notes.clone())?;
    let clock = clock::ClockPlugin::new(plugin.runtime());
    App::new()
        // 配置根取编译期 crate 目录只为仓库内从任意目录启动，应用不调用 `config`，按工作目录读取。
        .config(ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR")))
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
