mod admin;
mod clock;
mod notes;
mod pages;
mod upload;

use kxed::plugins::livecell::LivecellPlugin;
use kxed::prelude::*;
use kxed::RuntimeConfig;
use pages::{detail, editors, events, panel, users, PageA, PageB, PagePrivate};

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    pages::SAVES.store(0, std::sync::atomic::Ordering::Release);
    let users = users::Users::seed();
    let orders = detail::Orders::seed();
    let notes = notes::Notes::seed();
    let plugin = LivecellPlugin::new()
        .upload_handler(upload::handler())
        .page("/", PageA::default)?
        .page("/a", PageA::default)?
        .page("/b", || PageB)?
        .page("/private", || PagePrivate)?
        .page("/users", move || users.page())?
        .page("/detail", move || orders.page())?
        .page("/editors", editors::EditorsPage::default)?
        .page("/events", events::EventsPage::default)?
        .page("/panel", panel::PanelPage::default)?;
    admin::register(&plugin.runtime(), notes)?;
    let clock = clock::ClockPlugin::new(plugin.runtime());
    let http_bind = std::env::var("KXED_EXAMPLE_HTTP_BIND")
        .unwrap_or_else(|_| "127.0.0.1:18080".to_string())
        .parse()?;
    App::new()
        .runtime_config(RuntimeConfig::ephemeral()?)
        .http_bind(http_bind)
        .plugin(plugin)
        .plugin(clock)
        .run()
        .await
}
