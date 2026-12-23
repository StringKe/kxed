mod action_positions;
mod admin;
mod brand;
mod clock;
mod direct_storage;
mod notes;
mod pages;
mod shipments;
mod upload;

use kxed::axum::body::Bytes;
use kxed::axum::extract::Path as RoutePath;
use kxed::axum::http::{header, HeaderMap};
use kxed::plugins::http_client::{HttpClient, HttpClientConfig};
use kxed::plugins::livecell::{AssetSource, Layout, LivecellPlugin, Style};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use pages::{
    components, detail, editors, events, overlays, panel, plan, sizes, theme, users, widgets,
    PageA, PageB, PagePrivate,
};

const SAMPLE_CONTRACT: &[u8] = include_bytes!("../assets/contract.pdf");

#[kxed::main]
async fn main() -> kxed::Result<()> {
    pages::SAVES.store(0, std::sync::atomic::Ordering::Release);
    let users = users::Users::seed();
    let shared_users = users.clone();
    let orders = detail::Orders::seed();
    let checklist = plan::Checklist::seed();
    let foundation_style = Style {
        source: AssetSource::File {
            logical_path: "assets/foundation.css",
            content: include_str!("../assets/foundation.css"),
        },
    };
    let plugin = LivecellPlugin::new().with_layout(
        Layout::new()
            .with_head(brand::head_tags)
            .with_styles([foundation_style]),
    );
    let app = plugin.app_ctx();
    let images = std::sync::Arc::new(std::sync::Mutex::new(upload::UploadStore::default()));
    let http = HttpClient::new(&HttpClientConfig::default())?;
    let plugin = plugin
        .with_upload_handler(upload::handler(images.clone(), http))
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
        .page("/theme", theme::ThemePage::default)?
        .page("/plan", move || checklist.page())?;
    let notes = notes::Notes::seed();
    admin::register(
        &plugin.runtime(),
        notes.clone(),
        action_positions::ActionPositions::seed(),
        shipments::Shipments::seed(),
    )?;
    let clock = clock::ClockPlugin::new(plugin.runtime());
    let storage = direct_storage::DemoStorage::default();
    let uploads = storage.uploads()?;
    let bucket = storage.clone();
    App::new()
        // 配置根取编译期 crate 目录只为仓库内从任意目录启动，应用不调用 `config`，按工作目录读取。
        .config(ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR")))
        .provide(notes)
        .provide(shared_users)
        // 直传端点从 AppState 取 `ObjectStoreUploads`；它不是 UploadHandler，Avatar 的中转上传不受影响。
        .provide(uploads)
        .routes(move |router| {
            brand::routes(router);
            router.route(
                "/files/demo/contract.pdf",
                get(|| async { ([(header::CONTENT_TYPE, "application/pdf")], SAMPLE_CONTRACT) }),
            );
            router.route(
                widgets::BROKEN_IMAGE,
                get(|| async { ([(header::CONTENT_TYPE, "image/png")], "not an image") }),
            );
            // 编辑器页正文里的图片按 token 从这里取，地址与页面同源，默认 CSP 的 img-src 放行。
            router.route(
                upload::IMAGE_ROUTE,
                get(move |RoutePath(token): RoutePath<String>| {
                    let images = images.clone();
                    async move { upload::image(&images, &token) }
                }),
            );
            let bucket = bucket.clone();
            router.route(
                direct_storage::ROUTE,
                put(
                    move |RoutePath(key): RoutePath<String>, headers: HeaderMap, body: Bytes| {
                        let bucket = bucket.clone();
                        async move { bucket.put(key, headers, body).await }
                    },
                ),
            );
            router.fallback(kxed::plugins::livecell::not_found_page);
        })
        .plugin(SecurityPlugin::new())
        .plugin(plugin)
        .plugin(clock)
        .plugin(direct_storage::DemoStoragePlugin(storage))
        .run()
        .await
}
