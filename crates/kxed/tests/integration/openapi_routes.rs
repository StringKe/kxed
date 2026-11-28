//! `Router::api` 一条登记同时挂路由与进文档：组前缀进文档路径，组 layer 照常作用，写错的路径与跨路径的 `routes!` 成为启动错误且不进文档。
//! schema derive 只经 `kxed::plugins::openapi::utoipa` 引入，应用不直接依赖 utoipa。

use kxed::axum::extract::Request;
use kxed::axum::middleware::{from_fn, Next};
use kxed::axum::response::Response;
use kxed::plugins::openapi::{routes, utoipa, OpenApiPlugin};
use kxed::prelude::*;
use kxed::testing::TestApp;
use serde_json::{json, Value};

#[derive(Serialize, utoipa::ToSchema)]
struct Note {
    id: i64,
    title: String,
}

#[derive(Deserialize, utoipa::ToSchema)]
struct NoteTitle {
    title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
struct Tick {
    n: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
struct TicksInput {
    #[garde(skip)]
    id: String,
}

#[subscription(name = "openapi_it.ticks", topic = "openapi.{id}", public)]
async fn ticks(_ctx: &AppCtx, _input: TicksInput) -> Result<Streamed<Tick>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter([Ok(Tick {
        n: 1,
    })])))
}

#[utoipa::path(get, path = "/notes", params(PageQuery), responses(
    (status = 200, body = Collection<String>),
    (status = 400, body = AppErr),
))]
async fn list(page: PageQuery) -> Result<Collection<String>, AppErr> {
    Ok(Collection::paged(vec!["first".to_owned()], 1, &page))
}

#[utoipa::path(post, path = "/notes", responses((status = 201, description = "Created")))]
async fn create() -> StatusCode {
    StatusCode::CREATED
}

#[utoipa::path(
    put, path = "/notes/{id}", request_body = NoteTitle,
    params(("id" = i64, Path, description = "Note id")),
    responses((status = 200, body = Note), (status = 422, body = AppErr)),
)]
async fn rename(
    _ctx: AppCtx,
    Path(id): Path<i64>,
    Json(input): Json<NoteTitle>,
) -> Result<Json<Note>, AppErr> {
    Ok(Json(Note {
        id,
        title: input.title,
    }))
}

#[utoipa::path(delete, path = "/notes/{id}", responses((status = 204, description = "Deleted")))]
async fn destroy() -> StatusCode {
    StatusCode::NO_CONTENT
}

#[utoipa::path(get, path = "metrics", responses((status = 200, description = "Never mounted")))]
async fn misspelled() -> &'static str {
    "never mounted"
}

async fn staff_only(request: Request, next: Next) -> Result<Response, AppErr> {
    if request.headers().contains_key("x-staff") {
        Ok(next.run(request).await)
    } else {
        Err(AppErr::forbidden())
    }
}

/// `/asyncapi.json` 由 `events` 段生成：每个带 topic 的 subscription 一个 channel，列出事件名与元素 schema。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn asyncapi_lists_subscriptions_by_topic() {
    let app = App::new().plugin(OpenApiPlugin::new());
    let app = TestApp::start(app).await.unwrap();
    let document: Value = app.get("/asyncapi.json").await.assert_status(200).json();
    assert_eq!(document["asyncapi"], "3.0.0", "{document}");
    let channel = &document["channels"]["openapi.{id}"];
    assert_eq!(channel["address"], "openapi.{id}");
    assert!(channel["messages"]["Tick"].is_object(), "{channel}");
    assert_eq!(channel["x-kxed-delivery"], "ordered");
    let operation = &document["operations"]["openapi_it.ticks"];
    assert_eq!(operation["action"], "receive", "{operation}");
    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn grouped_api_routes_serve_and_appear_with_their_prefix() {
    let app = App::new()
        .routes(|router| {
            router.group("/v1", |v1| {
                v1.api(routes!(list, create));
            });
        })
        .plugin(OpenApiPlugin::new());
    let app = TestApp::start(app).await.unwrap();
    app.get("/v1/notes?per_page=5")
        .await
        .assert_status(200)
        .assert_json_path("/meta/per_page", 5);
    app.post("/v1/notes").await.assert_status(201);
    let document: Value = app.get("/openapi.json").await.assert_status(200).json();
    let notes = &document["paths"]["/v1/notes"];
    assert!(
        notes["get"].is_object() && notes["post"].is_object(),
        "{notes}"
    );
    assert!(document["paths"].get("/notes").is_none(), "{document}");
    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_handler_with_app_ctx_path_and_json_body_serves_and_documents_its_request_body() {
    let app = App::new()
        .routes(|router| {
            router.api(routes!(rename));
        })
        .plugin(OpenApiPlugin::new());
    let app = TestApp::start(app).await.unwrap();
    app.put_json("/notes/7", &json!({"title": "renamed"}))
        .await
        .assert_status(200)
        .assert_json(json!({"id": 7, "title": "renamed"}));
    let document: Value = app.get("/openapi.json").await.assert_status(200).json();
    let operation = &document["paths"]["/notes/{id}"]["put"];
    let body = &operation["requestBody"]["content"]["application/json"]["schema"]["$ref"];
    assert_eq!(body, "#/components/schemas/NoteTitle", "{operation}");
    assert_eq!(operation["parameters"][0]["in"], "path", "{operation}");
    let schemas = &document["components"]["schemas"];
    assert!(
        schemas["NoteTitle"]["properties"]["title"].is_object(),
        "{schemas}"
    );
    app.shutdown().await.unwrap();
}

/// 嵌套组的前缀逐层拼进文档路径，路径参数保留在模板里，未加前缀的路径不出现。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nested_groups_prefix_api_paths_and_keep_their_path_parameters() {
    let app = App::new()
        .routes(|router| {
            router.group("/v1", |v1| {
                v1.group("/staff", |staff| {
                    staff.api(routes!(rename));
                });
            });
        })
        .plugin(OpenApiPlugin::new());
    let app = TestApp::start(app).await.unwrap();
    app.put_json("/v1/staff/notes/9", &json!({"title": "moved"}))
        .await
        .assert_status(200)
        .assert_json(json!({"id": 9, "title": "moved"}));
    let document: Value = app.get("/openapi.json").await.assert_status(200).json();
    let parameter = &document["paths"]["/v1/staff/notes/{id}"]["put"]["parameters"][0];
    assert_eq!(parameter["name"], "id", "{document}");
    assert_eq!(parameter["in"], "path");
    for unprefixed in ["/notes/{id}", "/staff/notes/{id}", "/v1/notes/{id}"] {
        assert!(document["paths"].get(unprefixed).is_none(), "{unprefixed}");
    }
    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_layer_guards_api_routes_that_stay_in_the_document() {
    let app = App::new()
        .routes(|router| {
            router.group("/staff", |staff| {
                staff.layer(from_fn(staff_only)).api(routes!(destroy));
            });
        })
        .plugin(OpenApiPlugin::new());
    let app = TestApp::start(app).await.unwrap();
    app.delete("/staff/notes/7").await.assert_status(403);
    app.delete("/staff/notes/7")
        .header("x-staff", "1")
        .await
        .assert_status(204);
    let document: Value = app.get("/openapi.json").await.assert_status(200).json();
    assert!(
        document["paths"]["/staff/notes/{id}"]["delete"].is_object(),
        "{document}"
    );
    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_path_without_a_leading_slash_fails_startup() {
    let app = App::new()
        .routes(|router| {
            router.api(routes!(misspelled));
        })
        .plugin(OpenApiPlugin::new());
    let error = TestApp::start(app).await.err().expect("startup fails");
    assert!(error.to_string().contains("must start with '/'"), "{error}");
}

/// 一次 `routes!` 的 handler 合成同一个方法路由，跨路径时挂到每条路径上会多出未文档化的方法，所以整条登记拒绝。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handlers_of_two_paths_in_one_routes_call_fail_startup() {
    let app = App::new()
        .routes(|router| {
            router.api(routes!(list, destroy));
        })
        .plugin(OpenApiPlugin::new());
    let error = TestApp::start(app).await.err().expect("startup fails");
    let message = error.to_string();
    assert!(message.contains("more than one path"), "{message}");
    assert!(message.contains("/notes, /notes/{id}"), "{message}");
}

/// `Router::api` 与 `route` 同走一张路由表，同一路径同一方法登记两次是启动错误。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_same_api_route_registered_twice_fails_startup() {
    let app = App::new()
        .routes(|router| {
            router.api(routes!(list)).api(routes!(list));
        })
        .plugin(OpenApiPlugin::new());
    let error = TestApp::start(app).await.err().expect("startup fails");
    let message = error.to_string();
    assert!(
        message.contains("conflicting HTTP route /notes"),
        "{message}"
    );
}

/// 文档与参考页挂在 plugin 的路由上，同样受 `auth.default_policy` 约束：写进 `auth.anonymous_paths` 才公开。
#[cfg(feature = "auth")]
mod behind_auth {
    use super::*;
    use kxed::plugins::auth::{
        AuthError, AuthPlugin, AuthSessionValidator, MemoryAuthStore, StoredAuthSession,
    };

    struct Anyone;

    impl AuthSessionValidator for Anyone {
        async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
            Ok(true)
        }
    }

    async fn start(anonymous: Value) -> TestApp {
        let config = kxed::testing::config()
            .with_override("auth.anonymous_paths", anonymous)
            .unwrap()
            .with_override("openapi.docs_path", "/docs")
            .unwrap();
        let auth = AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), Anyone);
        let app = App::new()
            .config(config)
            .plugin(auth)
            .plugin(OpenApiPlugin::new());
        TestApp::start(app).await.unwrap()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_document_answers_401_until_its_paths_are_anonymous() {
        let app = start(json!([])).await;
        app.get("/openapi.json").await.assert_status(401);
        app.get("/docs").await.assert_status(401);
        app.shutdown().await.unwrap();

        let app = start(json!(["/openapi.json", "/docs"])).await;
        app.get("/openapi.json").await.assert_status(200);
        app.get("/docs").await.assert_status(200);
        app.get("/docs/init.js").await.assert_status(200);
        app.shutdown().await.unwrap();
    }
}
