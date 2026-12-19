use kxed::plugins::web_ssr::{
    KxedSsrContext, KxedSsrRequest, KxedSsrServerOnly, KxedSsrViewer, SsrRenderConfig, SsrRenderer,
};
use kxed::prelude::*;
use kxed::serde_json::json;
use std::collections::BTreeMap;

const TEMPLATE_BUNDLE: &str = r#"
export async function render(req) {
    const site = req.context.plugins.website;
    const heading = site.byLocale[req.context.locale] ?? site.byLocale[req.context.fallbackLocale];
    return {
        status: 200,
        html: `<!doctype html><html lang="${req.context.locale}"><head><title>${heading}</title><!--ws:head--></head><body><h1>${heading}</h1><!--ws:state--></body></html>`,
        htmlAttrs: { lang: req.context.locale },
    };
}
"#;

fn request(url: &str, locale: &str) -> KxedSsrRequest {
    let mut plugins = BTreeMap::new();
    plugins.insert(
        "website".to_owned(),
        json!({ "byLocale": { "en": "Hello world", "hi": "नमस्ते दुनिया" } }),
    );
    KxedSsrRequest {
        url: url.to_owned(),
        method: "GET".to_owned(),
        headers: BTreeMap::new(),
        cookies: BTreeMap::new(),
        context: KxedSsrContext {
            locale: locale.to_owned(),
            fallback_locale: "en".to_owned(),
            tenant: None,
            viewer: KxedSsrViewer::default(),
            flags: BTreeMap::new(),
            trace_id: "example".to_owned(),
            build_id: "T-001@1.0.0".to_owned(),
            api_version: 1,
            server_only: KxedSsrServerOnly::default(),
            plugins,
        },
    }
}

#[tokio::main]
async fn main() -> kxed::Result<()> {
    let renderer = SsrRenderer::new(SsrRenderConfig::default().with_pool_size(2))
        .await
        .map_err(|err| AppErr::internal(err.to_string()))?;
    let template = renderer
        .compile(TEMPLATE_BUNDLE)
        .await
        .map_err(|err| AppErr::internal(err.to_string()))?;
    for (path, locale) in [("/en/", "en"), ("/hi/", "hi")] {
        let rendered = template
            .render(request(&format!("https://site.example{path}"), locale))
            .await
            .map_err(|err| AppErr::internal(err.to_string()))?;
        println!("{}", rendered.html);
    }
    renderer.shutdown().await;
    Ok(())
}
