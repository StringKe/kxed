use crate::support::{documented, fetch};
use kxed_core::ConfigLoader;
use kxed_core::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use kxed_core::http::{Method, Router, StatusCode};
use kxed_core::plugin::Plugin;
use kxed_core::testing::PluginHarness;
use kxed_plugins::openapi::utoipa::openapi::path::{HttpMethod, Operation, PathItem, Paths};
use kxed_plugins::openapi::utoipa::openapi::security::{
    ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme,
};
use kxed_plugins::openapi::utoipa::openapi::tag::Tag;
use kxed_plugins::openapi::utoipa::openapi::{ComponentsBuilder, Info, OpenApi, OpenApiBuilder};
use kxed_plugins::openapi::{OpenApiPlugin, RouteDocs, methods};
use serde_json::Value;

/// 应用用 `#[derive(utoipa::OpenApi)]` 写的附加文档：一个标签、一个安全方案与一条不经 `Router::api` 的路径。
fn attached(tag: &str, scheme: &str, path: &str) -> OpenApi {
    let security = match scheme {
        "bearer" => SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
        _ => SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::new("x-api-key"))),
    };
    let components = ComponentsBuilder::new()
        .security_scheme(scheme, security)
        .build();
    let mut paths = Paths::new();
    let item = PathItem::new(HttpMethod::Get, Operation::new());
    paths.paths.insert(path.to_owned(), item);
    OpenApiBuilder::new()
        .paths(paths)
        .tags(Some([Tag::new(tag)]))
        .components(Some(components))
        .build()
}

async fn document_of(plugin: OpenApiPlugin, docs: Option<RouteDocs>) -> Value {
    Box::pin(async move {
        let harness = PluginHarness::new().config_override("openapi.version", "2.0.0");
        let harness = match docs {
            Some(docs) => harness.state(docs),
            None => harness,
        };
        let mut running = harness
            .plugin(plugin)
            .boot_http(Router::new(), None)
            .await
            .unwrap();
        let http = running.http().unwrap();
        let (status, _, body) = fetch(&http, "/openapi.json").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        running.shutdown().await.unwrap();
        serde_json::from_str(&body).unwrap()
    })
    .await
}

fn tag_names(document: &Value) -> Vec<&str> {
    let tags = document["tags"].as_array().unwrap();
    tags.iter()
        .map(|tag| tag["name"].as_str().unwrap())
        .collect()
}

/// `with_document` 的标签、安全方案与路径和 `Router::api` 登记的路由合成一份文档，谁也不覆盖谁。
#[tokio::test]
async fn an_attached_document_keeps_its_tags_schemes_and_paths_beside_the_registered_routes() {
    let (_, docs) = documented();
    let plugin = OpenApiPlugin::new().with_document(attached("notes", "bearer", "/health"));
    let document = document_of(plugin, Some(docs)).await;
    assert_eq!(tag_names(&document), ["notes"]);
    assert!(document["components"]["securitySchemes"]["bearer"].is_object());
    let paths = &document["paths"];
    for path in ["/notes", "/feed", "/health"] {
        assert!(paths[path]["get"].is_object(), "{path}: {paths}");
    }
    assert!(document["components"]["schemas"]["AppErr"].is_object());
}

#[tokio::test]
async fn with_document_called_twice_merges_both_documents() {
    let plugin = OpenApiPlugin::new()
        .with_document(attached("notes", "bearer", "/health"))
        .with_document(attached("admin", "api_key", "/status"));
    let document = document_of(plugin, None).await;
    assert_eq!(tag_names(&document), ["notes", "admin"]);
    let schemes = &document["components"]["securitySchemes"];
    assert!(
        schemes["bearer"].is_object() && schemes["api_key"].is_object(),
        "{schemes}"
    );
    assert!(document["paths"]["/health"]["get"].is_object());
    assert!(document["paths"]["/status"]["get"].is_object());
}

/// `info` 只取 `openapi.title` 与 `openapi.version`，附加文档里的 `info` 不生效。
#[tokio::test]
async fn the_info_comes_from_the_config_not_from_the_attached_document() {
    let other = OpenApiBuilder::new()
        .info(Info::new("Attached title", "9.9.9"))
        .build();
    let document = document_of(OpenApiPlugin::new().with_document(other), None).await;
    assert_eq!(document["info"]["title"], "API");
    assert_eq!(document["info"]["version"], "2.0.0");
    assert_eq!(document["openapi"], "3.1.0");
}

/// 没有经 `Router::api` 登记任何路由时，文档仍然可取，paths 为空，`AppErr` 照常在 components 里。
#[tokio::test]
async fn without_registered_routes_the_document_is_empty_but_served() {
    let document = document_of(OpenApiPlugin::new(), None).await;
    assert_eq!(document["paths"], serde_json::json!({}));
    assert!(document["components"]["schemas"]["AppErr"].is_object());
}

/// 同一路径分两次登记不同方法时合成一个 path item，`methods` 按描述过的操作列出方法。
#[tokio::test]
async fn one_path_registered_twice_keeps_both_methods_in_one_item() {
    let mut docs = RouteDocs::default();
    assert!(docs.is_empty());
    let read = PathItem::new(HttpMethod::Get, Operation::new());
    let write = PathItem::new(HttpMethod::Post, Operation::new());
    docs.add("/notes", read.clone(), Vec::new());
    docs.add("/notes", write, Vec::new());
    let mut more = RouteDocs::default();
    more.add("/feed", read.clone(), Vec::new());
    docs.merge(more);
    assert!(!docs.is_empty());
    assert_eq!(docs.paths().collect::<Vec<_>>(), ["/feed", "/notes"]);
    assert_eq!(methods(&read), [Method::GET]);

    let document = document_of(OpenApiPlugin::new(), Some(docs)).await;
    let notes = &document["paths"]["/notes"];
    assert!(
        notes["get"].is_object() && notes["post"].is_object(),
        "{notes}"
    );
    assert!(document["paths"]["/feed"]["get"].is_object());
}

/// `routes` 命令经 `Plugin::routes` 列出文档地址，设了 `openapi.docs_path` 时另列参考页与两份脚本。
#[test]
fn the_routes_command_lists_the_document_and_the_reference_page() {
    let listed = |overrides: &[(&str, &str)]| {
        let mut loader = ConfigLoader::testing();
        for (key, value) in overrides {
            loader = loader.with_override(key, *value).unwrap();
        }
        let config = loader.load().unwrap();
        let routes = OpenApiPlugin::new().routes(&config).unwrap();
        routes
            .into_iter()
            .map(|route| {
                assert_eq!(route.methods, [Method::GET], "{}", route.path);
                route.path
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(listed(&[]), ["/openapi.json", "/asyncapi.json"]);
    assert_eq!(
        listed(&[
            ("openapi.path", "/api/openapi.json"),
            ("openapi.docs_path", "/api/docs")
        ]),
        [
            "/api/openapi.json",
            "/asyncapi.json",
            "/api/docs",
            "/api/docs/init.js",
            "/api/docs/scalar.js"
        ]
    );
}

/// 参考页每次重新校验，带版本查询串的 Scalar 构建长期缓存；页面 CSP 不放行外部来源，也不允许被嵌入。
#[tokio::test]
async fn the_reference_page_and_its_scripts_carry_their_own_cache_and_frame_policy() {
    let mut running = PluginHarness::new()
        .config_override("openapi.docs_path", "/docs")
        .plugin(OpenApiPlugin::new())
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let (status, headers, page) = fetch(&http, "/docs").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers[CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    assert_eq!(headers[CACHE_CONTROL], "no-cache");
    let policy = headers[CONTENT_SECURITY_POLICY].to_str().unwrap();
    for directive in [
        "default-src 'self'",
        "connect-src 'self'",
        "frame-ancestors 'none'",
    ] {
        assert!(policy.contains(directive), "{directive}: {policy}");
    }
    assert!(page.contains("<div id=\"app\"></div>"), "{page}");
    let (status, headers, _) = fetch(&http, "/docs/scalar.js").await;
    assert_eq!(status, StatusCode::OK);
    let cache = headers[CACHE_CONTROL].to_str().unwrap();
    assert!(cache.contains("immutable"), "{cache}");
    let (_, headers, script) = fetch(&http, "/docs/init.js").await;
    assert!(
        headers[CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/javascript")
    );
    assert!(script.contains("\"/openapi.json\""), "{script}");
    assert!(script.contains("telemetry: false"), "{script}");
    running.shutdown().await.unwrap();
}

/// 自定义 `openapi.path` 与 `openapi.docs_path` 时仅挂载配置的文档地址、参考页及其两份脚本，默认路径返回 404。
#[tokio::test]
async fn only_the_configured_addresses_are_served() {
    let mut running = PluginHarness::new()
        .config_override("openapi.path", "/api/openapi.json")
        .config_override("openapi.docs_path", "/api/docs")
        .plugin(OpenApiPlugin::new())
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    for (path, expected) in [
        ("/api/openapi.json", StatusCode::OK),
        ("/openapi.json", StatusCode::NOT_FOUND),
        ("/api/docs/other.js", StatusCode::NOT_FOUND),
        ("/docs", StatusCode::NOT_FOUND),
    ] {
        let (status, _, _) = fetch(&http, path).await;
        assert_eq!(status, expected, "{path}");
    }
    running.shutdown().await.unwrap();
}
