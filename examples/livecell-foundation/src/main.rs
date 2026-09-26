mod admin;
mod notes;
mod pages;
mod upload;

use kxed::plugins::livecell::elements::{HtmlDiv, ToHtml};
use kxed::plugins::livecell::{Effect, LivecellPlugin};
use kxed::prelude::*;
use kxed::RuntimeConfig;
use pages::{detail, editors, events, panel, users, PageA, PageB, PagePrivate};
use std::time::Duration;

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
    let runtime = plugin.runtime();
    kxed::tokio::spawn(async move {
        let mut tick = 0_u64;
        loop {
            kxed::tokio::time::sleep(Duration::from_secs(2)).await;
            tick += 1;
            let _ = runtime
                .push(
                    "public:clock",
                    Effect::Morph {
                        target: "clock".to_string(),
                        html: HtmlDiv::new()
                            .id("lc-clock")
                            .data("livecell-id", "clock")
                            .child(kxed::plugins::livecell::Html::text(&format!(
                                "Realtime {tick}"
                            )))
                            .to_html()
                            .into_string(),
                    },
                )
                .await;
        }
    });
    let http_bind = std::env::var("KXED_EXAMPLE_HTTP_BIND")
        .unwrap_or_else(|_| "127.0.0.1:18080".to_string())
        .parse()?;
    App::new()
        .runtime_config(RuntimeConfig::ephemeral()?)
        .http_bind(http_bind)
        .plugin(plugin)
        .run()
        .await
}
