mod contact;
mod dashboard;
mod detail;
mod form;
mod pages;
mod users;

use kxed::plugins::livewire::elements::{HtmlDiv, ToHtml};
use kxed::plugins::livewire::{Effect, LivewirePlugin, UploadHandler, UploadedFile};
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
    let uploads = Arc::new(Mutex::new(HashMap::<String, Vec<u8>>::new()));
    let upload_store = uploads.clone();
    let plugin = LivewirePlugin::new()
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
        .page("/detail", move || orders.page())?;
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
                            .id("lw-clock")
                            .data("livewire-id", "clock")
                            .child(kxed::plugins::livewire::Html::text(&format!(
                                "Realtime {tick}"
                            )))
                            .to_html()
                            .into_string(),
                    },
                )
                .await;
        }
    });
    App::new()
        .runtime_config(RuntimeConfig::ephemeral()?)
        .http_bind("127.0.0.1:18080".parse().unwrap())
        .plugin(plugin)
        .run()
        .await
}
