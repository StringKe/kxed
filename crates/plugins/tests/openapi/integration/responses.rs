//! 文档与真实响应对得上：路径参数路由的参数描述，422 错误体的每个键都在 `AppErr` schema 里，未开参考页时它的地址都不存在。

use crate::support::fetch;
use axum::body::Body;
use axum::extract::Path;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use kxed_core::plugin::Plugin;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppErr, ConfigLoader, FieldViolation};
use kxed_plugins::openapi::{utoipa, OpenApiPlugin, RouteDocs, Routes};
use serde_json::Value;
use tower::ServiceExt;

#[utoipa::path(get, path = "/notes/{id}", params(("id" = u64, Path, description = "Note id")), responses(
    (status = 200, body = String),
))]
async fn note(Path(id): Path<u64>) -> String {
    format!("note {id}")
}

#[utoipa::path(post, path = "/notes", responses((status = 422, body = AppErr)))]
async fn create() -> Result<String, AppErr> {
    let violation =
        FieldViolation::new("title", "length", "title is too short").with_param("min", "3");
    Err(AppErr::unprocessable("the note is invalid")
        .with_code("validation_failed")
        .with_detail("parameter", "title")
        .with_violation(violation))
}

/// 与 facade 的 `Router::api` 相同的登记：路径进 `RouteDocs`，方法路由挂进 axum Router。
fn mounted(entries: Vec<Routes>) -> (Router, RouteDocs) {
    let (mut router, mut docs) = (Router::new(), RouteDocs::default());
    for (schemas, paths, route) in entries {
        for (path, item) in paths.paths {
            router = router.route(&path, route.clone());
            docs.add(&path, item, schemas.clone());
        }
    }
    (router, docs)
}

async fn boot(router: Router, docs: RouteDocs) -> (RunningPluginHarness, Router, Value) {
    let running = PluginHarness::new()
        .state(docs)
        .plugin(OpenApiPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let http = running.http().unwrap();
    let (status, _, body) = fetch(&http, "/openapi.json").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (running, http, serde_json::from_str(&body).unwrap())
}

/// 路径参数在文档里是必填的 path 参数，路由本身按同一个模板取值。
#[tokio::test]
async fn a_path_parameter_route_serves_and_documents_its_parameter() {
    let (router, docs) = mounted(vec![kxed_plugins::openapi::routes!(note)]);
    let (mut running, http, document) = boot(router, docs).await;
    let parameter = &document["paths"]["/notes/{id}"]["get"]["parameters"][0];
    assert_eq!(parameter["name"], "id", "{document}");
    assert_eq!(parameter["in"], "path");
    assert_eq!(parameter["required"], true);
    assert_eq!(parameter["schema"]["type"], "integer");
    let (status, _, body) = fetch(&http, "/notes/7").await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "note 7"));
    running.shutdown().await.unwrap();
}

/// 422 的响应体逐键对照文档里的 `AppErr`：顶层与 `violations` 条目的必填键都在，没有 schema 之外的非字符串键。
#[tokio::test]
async fn a_422_body_matches_the_documented_app_err_schema() {
    let (router, docs) = mounted(vec![kxed_plugins::openapi::routes!(create)]);
    let (mut running, http, document) = boot(router, docs).await;
    let failed = &document["paths"]["/notes"]["post"]["responses"]["422"];
    let reference = &failed["content"]["application/json"]["schema"]["$ref"];
    assert_eq!(reference, "#/components/schemas/AppErr", "{failed}");
    let request = Request::post("/notes").body(Body::empty()).unwrap();
    let response = http.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    let schema = &document["components"]["schemas"]["AppErr"];
    conforms(&body, schema);
    let item = &schema["properties"]["violations"]["items"];
    let violations = body["violations"].as_array().unwrap();
    assert_eq!(violations.len(), 1, "{body}");
    conforms(&violations[0], item);
    assert_eq!(body["fields"]["title"][0], "title is too short");
    running.shutdown().await.unwrap();
}

/// `value` 带齐 `schema` 的必填键；不在 `properties` 里的键只能是 `additionalProperties` 允许的字符串。
fn conforms(value: &Value, schema: &Value) {
    let object = value.as_object().unwrap();
    for required in schema["required"].as_array().unwrap() {
        let key = required.as_str().unwrap();
        assert!(object.contains_key(key), "{key} missing from {value}");
    }
    let properties = schema["properties"].as_object().unwrap();
    for (key, field) in object {
        match properties.get(key) {
            Some(declared) => assert!(
                matches_type(field, declared),
                "{key}: {field} vs {declared}"
            ),
            None => {
                let extra = &schema["additionalProperties"]["type"];
                assert!(
                    extra == "string" && field.is_string(),
                    "{key} is not in the schema"
                );
            }
        }
    }
}

fn matches_type(value: &Value, declared: &Value) -> bool {
    match &declared["type"] {
        Value::String(ty) => matches_primitive(value, ty),
        Value::Array(types) => types
            .iter()
            .filter_map(Value::as_str)
            .any(|ty| matches_primitive(value, ty)),
        Value::Null => value.is_object(),
        _ => false,
    }
}

fn matches_primitive(value: &Value, ty: &str) -> bool {
    match ty {
        "string" => value.is_string(),
        "array" => value.is_array(),
        "integer" => value.is_u64() || value.is_i64(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "object" => value.is_object(),
        _ => false,
    }
}

/// 不设 `openapi.docs_path` 时参考页、两份脚本都不挂，`routes` 只列 OpenAPI 与 AsyncAPI 文档地址。
#[tokio::test]
async fn without_a_docs_path_no_reference_page_address_is_served() {
    let config = ConfigLoader::testing().load().unwrap();
    let routes = OpenApiPlugin::new().routes(&config).unwrap();
    let listed: Vec<_> = routes.into_iter().map(|route| route.path).collect();
    assert_eq!(listed, ["/openapi.json", "/asyncapi.json"]);
    let (mut running, http, _) = boot(Router::new(), RouteDocs::default()).await;
    for path in [
        "/docs",
        "/docs/init.js",
        "/docs/scalar.js",
        "/openapi.json/docs",
    ] {
        let (status, _, _) = fetch(&http, path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
    running.shutdown().await.unwrap();
}
