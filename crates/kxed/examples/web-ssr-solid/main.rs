use kxed::axum::response::IntoResponse;
use kxed::axum::routing::get;
use kxed::axum::Router as AxumRouter;
use kxed::http::pwa::{service_worker_response, ManifestIcon, WebManifest};
use kxed::plugins::web_ssr::{
    escape_html, push_response_cookie, SsrContributeCtx, SsrContribution, SsrContributor,
    SsrCookiePolicy, SsrDocumentHook, SsrDocumentHookCtx, SsrDocumentHookSlot, SsrHookOutput,
    SsrSetCookie, WebSsrPlugin, DEFAULT_MAX_SSR_CALLS, DEFAULT_MEMORY_LIMIT_BYTES,
    DEFAULT_STACK_LIMIT_BYTES,
};
use kxed::prelude::*;
use kxed::serde_json::json;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

const SW_SOURCE: &str = include_str!("web/public/sw.js");
const ICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="14" fill="#0284c7"/><text x="32" y="42" font-size="28" font-family="sans-serif" font-weight="bold" text-anchor="middle" fill="#ffffff">K</text></svg>"##;

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct NoteItem {
    id: u64,
    title: String,
    body: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
struct OverviewInput {
    #[garde(skip)]
    route: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct OverviewReply {
    app_name: String,
    route: String,
    server_time: String,
    notes: Vec<NoteItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SaveNoteInput {
    #[garde(length(min = 1, max = 80))]
    title: String,
    #[garde(length(min = 1, max = 500))]
    body: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SaveNoteReply {
    note: NoteItem,
    total_notes: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SetThemeInput {
    #[garde(skip)]
    theme: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct SetThemeReply {
    theme: String,
}

fn notes_store() -> &'static RwLock<Vec<NoteItem>> {
    static NOTES: OnceLock<RwLock<Vec<NoteItem>>> = OnceLock::new();
    NOTES.get_or_init(|| {
        RwLock::new(vec![
            NoteItem {
                id: 1,
                title: "进程内 QuickJS-NG 渲染".to_owned(),
                body: "预热 AsyncRuntime 池与单请求隔离 AsyncContext，无 Node 常驻进程。"
                    .to_owned(),
            },
            NoteItem {
                id: 2,
                title: "零闪屏主题 Cookie".to_owned(),
                body: "服务端同时注入 html[data-theme] 与首屏脱水 RPC 数据。".to_owned(),
            },
        ])
    })
}

#[kxed::query(name = "demo.overview", public)]
async fn demo_overview(_ctx: &AppCtx, input: OverviewInput) -> Result<OverviewReply, AppErr> {
    let notes = notes_store()
        .read()
        .map_err(|_| AppErr::internal("notes lock poisoned"))?
        .clone();
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok(OverviewReply {
        app_name: "kxed-web-ssr-solid".to_owned(),
        route: input.route.unwrap_or_else(|| "/".to_owned()),
        server_time: format!("unix:{secs}"),
        notes,
    })
}

#[kxed::mutation(name = "demo.save_note", public)]
async fn demo_save_note(_ctx: &AppCtx, input: SaveNoteInput) -> Result<SaveNoteReply, AppErr> {
    let mut guard = notes_store()
        .write()
        .map_err(|_| AppErr::internal("notes lock poisoned"))?;
    let next_id = guard.last().map(|n| n.id + 1).unwrap_or(1);
    let note = NoteItem {
        id: next_id,
        title: input.title,
        body: input.body,
    };
    guard.push(note.clone());
    Ok(SaveNoteReply {
        note,
        total_notes: guard.len(),
    })
}

#[kxed::mutation(name = "demo.set_theme", public)]
async fn demo_set_theme(ctx: &AppCtx, input: SetThemeInput) -> Result<SetThemeReply, AppErr> {
    let theme = if input.theme == "dark" {
        "dark".to_owned()
    } else {
        "light".to_owned()
    };
    let mut theme_cookie = SsrSetCookie::new("theme", theme.clone());
    theme_cookie.http_only = Some(false);
    theme_cookie.max_age = Some(2_592_000);
    push_response_cookie(ctx, theme_cookie);
    Ok(SetThemeReply { theme })
}

struct SiteDemoContributor;

impl SsrContributor for SiteDemoContributor {
    fn namespace(&self) -> &str {
        "siteDemo"
    }

    fn contribute<'a>(
        &'a self,
        ctx: &'a SsrContributeCtx<'a>,
    ) -> Pin<Box<dyn Future<Output = Result<SsrContribution, AppErr>> + Send + 'a>> {
        Box::pin(async move {
            let theme = ctx
                .cookies
                .get("theme")
                .map(String::as_str)
                .unwrap_or("light");
            Ok(SsrContribution::new(
                json!({ "badge": "SsrContributor(web_ssr)", "theme": theme }),
                true,
            ))
        })
    }
}

struct PwaHeadHook;

impl SsrDocumentHook for PwaHeadHook {
    fn slot(&self) -> SsrDocumentHookSlot {
        SsrDocumentHookSlot::HeadEnd
    }

    fn render<'a>(
        &'a self,
        ctx: &'a SsrDocumentHookCtx<'a>,
    ) -> Pin<Box<dyn Future<Output = Result<SsrHookOutput, AppErr>> + Send + 'a>> {
        Box::pin(async move {
            let theme = ctx
                .cookies
                .get("theme")
                .map(String::as_str)
                .unwrap_or("light");
            let theme_color = if theme == "dark" {
                "#0b1120"
            } else {
                "#f8fafc"
            };
            let nonce_attr = ctx
                .csp_nonce
                .map(|n| format!(r#" nonce="{}""#, escape_html(n)))
                .unwrap_or_default();
            let html = format!(
                r#"<link rel="manifest" href="/manifest.webmanifest"><meta name="theme-color" content="{theme_color}"><script{nonce_attr}>window.__KXED_SSR_BOOT__=true;</script>"#
            );
            Ok(SsrHookOutput::html(html))
        })
    }
}

struct ThemeHtmlAttrsHook;

impl SsrDocumentHook for ThemeHtmlAttrsHook {
    fn slot(&self) -> SsrDocumentHookSlot {
        SsrDocumentHookSlot::HtmlAttrs
    }

    fn render<'a>(
        &'a self,
        ctx: &'a SsrDocumentHookCtx<'a>,
    ) -> Pin<Box<dyn Future<Output = Result<SsrHookOutput, AppErr>> + Send + 'a>> {
        Box::pin(async move {
            let theme = if ctx.cookies.get("theme").map(String::as_str) == Some("dark") {
                "dark"
            } else {
                "light"
            };
            let mut attrs = BTreeMap::new();
            attrs.insert("data-theme".to_owned(), theme.to_owned());
            Ok(SsrHookOutput::attrs(attrs))
        })
    }
}

async fn manifest_handler() -> impl IntoResponse {
    WebManifest::new("kxed Web SSR · SolidJS + PWA")
        .short_name("kxed SSR")
        .start_url("/")
        .display("standalone")
        .background_color("#f8fafc")
        .theme_color("#0284c7")
        .lang("zh-CN")
        .scope("/")
        .icon(
            ManifestIcon::new("/icon.svg")
                .sizes("any")
                .media_type("image/svg+xml")
                .purpose("any maskable"),
        )
        .into_response()
}

async fn sw_handler() -> impl IntoResponse {
    service_worker_response(SW_SOURCE, Some("/"))
}

async fn icon_handler() -> impl IntoResponse {
    (
        [(
            kxed::axum::http::header::CONTENT_TYPE,
            "image/svg+xml; charset=utf-8",
        )],
        ICON_SVG,
    )
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let dist_dir = std::env::var("WEB_SSR_DIR")
        .unwrap_or_else(|_| "crates/kxed/examples/web-ssr-solid/web/dist".to_owned());
    let bind =
        std::env::var("KXED__SERVER__HTTP__BIND").unwrap_or_else(|_| "127.0.0.1:8080".to_owned());
    let origin = std::env::var("WEB_SSR_ORIGIN").unwrap_or_else(|_| format!("http://{bind}"));
    let dev_vite = std::env::var("WEB_SSR_DEV_VITE").ok().as_deref() == Some("1");

    let stack_bytes = if cfg!(debug_assertions) {
        1024 * 1024
    } else {
        DEFAULT_STACK_LIMIT_BYTES
    };
    let mut plugin = WebSsrPlugin::new()
        .with_dir(dist_dir)
        .with_origin(origin)
        .with_runtime_bounds(
            DEFAULT_MEMORY_LIMIT_BYTES,
            stack_bytes,
            DEFAULT_MAX_SSR_CALLS,
        )
        .with_cookie_policy(SsrCookiePolicy::new().allow_cookies(["theme", "locale"]))
        .with_unrendered_routes(["/settings-spa"])
        .map_err(AppErr::wiring)?
        .with_contributor(SiteDemoContributor)
        .with_document_hook(ThemeHtmlAttrsHook)
        .with_document_hook(PwaHeadHook);

    if dev_vite {
        plugin = plugin.with_dev_vite();
    }

    let pwa_routes = AxumRouter::new()
        .route("/manifest.webmanifest", get(manifest_handler))
        .route("/sw.js", get(sw_handler))
        .route("/icon.svg", get(icon_handler));

    App::new()
        .routes(|r| {
            r.merge_axum(pwa_routes);
        })
        .plugin(plugin)
        .run()
        .await
}
