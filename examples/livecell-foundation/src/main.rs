mod contact;
mod dashboard;
mod detail;
mod editors;
mod events;
mod form;
mod notes;
mod pages;
mod panel;
mod users;

use kxed::plugins::livecell::elements::{HtmlDiv, ToHtml};
use kxed::plugins::livecell::fly::{CreatePage, EditPage, ListPage, ViewPage};
use kxed::plugins::livecell::{Effect, LivecellPlugin, UploadHandler, UploadedFile};
use kxed::prelude::*;
use kxed::RuntimeConfig;
use pages::{PageA, PageB, PagePrivate};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    pages::SAVES.store(0, std::sync::atomic::Ordering::Release);
    let users = users::Users::seed();
    let orders = detail::Orders::seed();
    let notes = notes::Notes::seed();
    let (note_list, note_create, note_view, note_edit) =
        (notes.clone(), notes.clone(), notes.clone(), notes);
    let uploads = Arc::new(Mutex::new(HashMap::<String, Vec<u8>>::new()));
    let upload_store = uploads.clone();
    let plugin = LivecellPlugin::new()
        .upload_handler(UploadHandler::new(move |request| {
            let upload_store = upload_store.clone();
            async move {
                if !request.content_type.starts_with("image/") {
                    return Err("not an image".to_string());
                }
                let token = format!("memory:{}/{}", request.page, request.name);
                let size = request.bytes.len() as u64;
                upload_store
                    .lock()
                    .expect("upload store")
                    .insert(token.clone(), request.bytes);
                Ok(UploadedFile {
                    token,
                    name: request.name,
                    content_type: request.content_type,
                    size,
                })
            }
        }))
        .page("/", PageA::default)?
        .page("/a", PageA::default)?
        .page("/b", || PageB)?
        .page("/private", || PagePrivate)?
        .page("/users", move || users.page())?
        .page("/detail", move || orders.page())?
        .page("/editors", editors::EditorsPage::default)?
        .page("/events", events::EventsPage::default)?
        .page("/panel", panel::PanelPage::default)?
        .page("/notes", move || ListPage::new(note_list.clone()))?
        .page("/notes/create", move || {
            CreatePage::new(note_create.clone())
        })?
        .page("/notes/{id}", move || ViewPage::new(note_view.clone()))?
        .page("/notes/{id}/edit", move || EditPage::new(note_edit.clone()))?;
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
