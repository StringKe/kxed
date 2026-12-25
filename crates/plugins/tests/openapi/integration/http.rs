use crate::support::{documented, fetch};
use kxed_core::http::header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use kxed_core::http::{Router, StatusCode};
use kxed_core::testing::PluginHarness;
use kxed_plugins::openapi::OpenApiPlugin;
use kxed_plugins::openapi::utoipa::openapi::security::{
    HttpAuthScheme, HttpBuilder, SecurityScheme,
};
use kxed_plugins::openapi::utoipa::openapi::{ComponentsBuilder, OpenApiBuilder};
use serde_json::Value;

fn bearer() -> kxed_plugins::openapi::utoipa::openapi::OpenApi {
    let scheme = SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build());
    let components = ComponentsBuilder::new()
        .security_scheme("bearer", scheme)
        .build();
    OpenApiBuilder::new().components(Some(components)).build()
}

/// 登记的路由、分页参数、列表外壳、错误体与附加的安全方案都进同一份文档，路由本身照常响应。
#[tokio::test]
async fn the_document_lists_registered_routes_with_framework_schemas() {
    let (router, docs) = documented();
    let mut running = PluginHarness::new()
        .config_override("openapi.title", "Notes API")
        .state(docs)
        .plugin(OpenApiPlugin::new().with_document(bearer()))
        .boot_http(router, None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let (status, headers, body) = fetch(&http, "/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[CONTENT_TYPE], "application/json");
    let document: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(document["info"]["title"], "Notes API");
    assert_eq!(document["info"]["version"], "1.0.0");

    let notes = &document["paths"]["/notes"]["get"];
    let names: Vec<&str> = notes["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|parameter| parameter["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["page", "per_page"]);
    assert_eq!(notes["parameters"][1]["schema"]["maximum"], 100);
    let listed = &notes["responses"]["200"]["content"]["application/json"]["schema"]["$ref"];
    let listed = listed
        .as_str()
        .unwrap()
        .trim_start_matches("#/components/schemas/");
    let collection = &document["components"]["schemas"][listed]["properties"];
    assert!(collection["data"].is_object(), "{listed}: {collection}");
    let failed = &notes["responses"]["400"]["content"]["application/json"]["schema"]["$ref"];
    assert_eq!(failed, "#/components/schemas/AppErr");

    let feed = &document["paths"]["/feed"]["get"]["parameters"];
    assert_eq!(feed[0]["name"], "after");
    assert_eq!(feed[1]["name"], "limit");

    let schemas = &document["components"]["schemas"];
    let error = &schemas["AppErr"]["properties"];
    assert!(
        error["violations"]["items"]["properties"]["rule"].is_object(),
        "{error}"
    );
    assert!(error["fields"].is_object(), "{error}");
    assert!(document["components"]["securitySchemes"]["bearer"].is_object());

    let (status, _, _) = fetch(&http, "/notes").await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = fetch(&http, "/docs").await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "the reference page is opt-in"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_reference_page_loads_its_own_script_under_its_own_policy() {
    let mut running = PluginHarness::new()
        .config_override("openapi.path", "/api/openapi.json")
        .config_override("openapi.docs_path", "/api/docs")
        .plugin(OpenApiPlugin::new())
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let (status, headers, page) = fetch(&http, "/api/docs").await;
    assert_eq!(status, StatusCode::OK);
    let policy = headers[CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert!(policy.contains("script-src 'self';"), "{policy}");
    assert!(!policy.contains("https://"), "{policy}");
    let sources: Vec<&str> = page
        .split("src=\"")
        .skip(1)
        .map(|rest| &rest[..rest.find('"').unwrap()])
        .collect();
    assert_eq!(sources.len(), 2, "{page}");
    assert!(sources[0].starts_with("/api/docs/scalar.js?v="), "{page}");
    assert_eq!(sources[1], "/api/docs/init.js");
    let (status, headers, scalar) = fetch(&http, "/api/docs/scalar.js").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers[CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/javascript")
    );
    assert!(scalar.contains("createApiReference"));
    let (status, _, script) = fetch(&http, "/api/docs/init.js").await;
    assert_eq!(status, StatusCode::OK);
    assert!(script.contains("\"/api/openapi.json\""), "{script}");
    assert!(script.contains("withDefaultFonts: false"), "{script}");
    let (status, _, document) = fetch(&http, "/api/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    let document: Value = serde_json::from_str(&document).unwrap();
    assert!(document["components"]["schemas"]["AppErr"].is_object());
    running.shutdown().await.unwrap();
}
