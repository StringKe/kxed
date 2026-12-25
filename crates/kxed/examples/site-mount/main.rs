use kxed::http::CoreRouter as AxumRouter;
use kxed::http::extract::Path;
use kxed::plugins::object_store::{ObjectPath, ObjectStoreClient, ObjectStorePlugin};
use kxed::plugins::site_mount::{
    AppCtxSiteMount, SiteMountArtifact, SiteMountHtmlRequest, SiteMountPlugin, SiteMountRegistry,
};
use kxed::prelude::*;

const INDEX_V1: &str = r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><title>站点挂载</title></head><body><h1>站点挂载示例（版本一）</h1><p data-state><!--ws:state--></p><script src="/assets/app-1a2b3c.js"></script></body></html>"#;
const INDEX_V2: &str = r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><title>站点挂载</title></head><body><h1>站点挂载示例（版本二）</h1><p data-state><!--ws:state--></p><script src="/assets/app-1a2b3c.js"></script></body></html>"#;
const ASSET: &str = r#"document.querySelector("[data-state]").textContent = "脚本已加载";"#;
const NOT_FOUND: &str = r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><title>404</title></head><body><h1>页面不存在</h1><p><!--ws:state--></p></body></html>"#;

const MANIFEST_V1: &str = r#"{"files":{"404.html":"06356193ee99fc8d4d26aab025009440c2b9dacf8523284e4666bbe20bc0ad56","assets/app-1a2b3c.js":"7b83587507246ff053ead45295cfc085d9d8d5fc61b995f0f6ffece516065c55","index.html":"083d91b3dcb39a8bfed2fc9feedca03c05e6168c2bbeb767c1579a55ccdc4916"}}"#;
const MANIFEST_V2: &str = r#"{"files":{"404.html":"06356193ee99fc8d4d26aab025009440c2b9dacf8523284e4666bbe20bc0ad56","assets/app-1a2b3c.js":"7b83587507246ff053ead45295cfc085d9d8d5fc61b995f0f6ffece516065c55","index.html":"7cbd379d913d1e16ab42c91ee654652a66e726d2136fa2612de630dde9e451e4"}}"#;

async fn seed(stores: &ObjectStoreClient, version: &str, index: &str) -> kxed::Result<()> {
    let manifest = if version == "v1" {
        MANIFEST_V1
    } else {
        MANIFEST_V2
    };
    for (rel, body) in [
        ("index.html", index),
        ("assets/app-1a2b3c.js", ASSET),
        ("404.html", NOT_FOUND),
    ] {
        stores
            .put(
                &ObjectPath::from(format!("sites/demo/{version}/{rel}")),
                body.as_bytes().to_vec(),
            )
            .await?;
    }
    stores
        .put(
            &ObjectPath::from(format!("sites/demo/{version}/release.json")),
            manifest.as_bytes().to_vec(),
        )
        .await?;
    Ok(())
}

async fn switch_version(ctx: AppCtx, Path(version): Path<String>) -> Result<StatusCode, AppErr> {
    let artifact = SiteMountArtifact::new("sites/demo", version)
        .map_err(|error| AppErr::bad_request(error.to_string()))?;
    ctx.site_mount()?
        .set("demo.localhost", artifact)
        .map_err(|error| AppErr::bad_request(error.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let base = std::path::PathBuf::from("target/site-mount-demo");
    let stores = ObjectStoreClient::local(base.join("objects"))?;
    seed(&stores, "v1", INDEX_V1).await?;
    seed(&stores, "v2", INDEX_V2).await?;

    let registry = SiteMountRegistry::new();
    registry.set(
        "demo.localhost",
        SiteMountArtifact::new("sites/demo", "v1")?,
    )?;

    let hook = |request: SiteMountHtmlRequest| {
        let placeholder = format!("主机 {}，路径 {}", request.host, request.path);
        async move { Ok::<String, AppErr>(request.html.replace("<!--ws:state-->", &placeholder)) }
    };
    let switch_routes = AxumRouter::new().route(
        "/switch/{version}",
        kxed::http::router::post(switch_version),
    );

    App::new()
        .routes(|router| {
            router.merge_http(switch_routes);
        })
        .plugin(ObjectStorePlugin::with_stores(stores))
        .plugin(
            SiteMountPlugin::new()
                .with_registry(registry)
                .with_cache_dir(base.join("cache"))
                .with_html_hook(hook),
        )
        .run()
        .await
}
