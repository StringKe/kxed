//! `auth.login` 与 `auth.login_two_factor` 是按需激活的内置 procedure：仅在显式调用 `AuthPlugin::with_accounts()`（或注册 `AccountApiPlugin`）时暴露，未启用时在 `/_rpc`、`_describe`、OpenAPI 与 MCP 中完全隐藏。

use kxed::plugins::auth::{
    AuthError, AuthPlugin, AuthPrincipal, AuthSessionValidator, MemoryAuthStore, StoredAuthSession,
};
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::testing::{config, TestApp};

#[query(name = "login_proc_it.ping", public)]
async fn ping(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("pong".to_owned())
}

struct AlwaysValid;

impl AuthSessionValidator for AlwaysValid {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

async fn start_with_accounts() -> (TestApp, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("login.sqlite").display()
    );
    let loader = config()
        .with_override("database.url", url)
        .unwrap()
        .with_override(
            "app.key",
            json!("ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw=="),
        )
        .unwrap()
        .with_override("auth.password.hash_memory_kib", 8)
        .unwrap()
        .with_override("auth.password.hash_iterations", 1)
        .unwrap();
    let app = TestApp::start(
        App::new()
            .config(loader)
            .plugin(SeaOrmPlugin::new())
            .plugin(AuthPlugin::new().with_accounts()),
    )
    .await
    .expect("start");
    (app, dir)
}

fn described_names(document: &Value) -> Vec<&str> {
    document["procedures"]
        .as_array()
        .expect("procedures")
        .iter()
        .filter_map(|item| item["name"].as_str())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_login_procedure_issues_a_token() {
    let (app, _dir) = start_with_accounts().await;
    let alice = app.create_account("Alice", "correct horse battery").await;

    let reply: Value = app
        .post_json(
            "/_rpc/auth.login",
            &json!({ "username": "alice", "password": "correct horse battery" }),
        )
        .await
        .assert_status(200)
        .json();

    assert!(
        reply["token"]
            .as_str()
            .is_some_and(|token| !token.is_empty()),
        "{reply}"
    );
    assert!(reply["two_factor"].is_null(), "{reply}");

    let signed_in = app.acting_as(alice).await;
    let described: Value = signed_in
        .get("/_rpc/_describe")
        .await
        .assert_status(200)
        .json();
    let names = described_names(&described);
    assert!(names.contains(&"auth.login"), "{names:?}");
    assert!(names.contains(&"auth.login_two_factor"), "{names:?}");
    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_password_is_rejected() {
    let (app, _dir) = start_with_accounts().await;
    app.create_account("Alice", "correct horse battery").await;

    app.post_json(
        "/_rpc/auth.login",
        &json!({ "username": "alice", "password": "wrong password" }),
    )
    .await
    .assert_status(401);

    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auth_plugin_without_accounts_hides_builtin_login_procedures_even_with_app_procedures() {
    let builder = App::new()
        .config(config())
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), AlwaysValid));
    #[cfg(feature = "openapi")]
    let builder = builder.plugin(kxed::plugins::openapi::OpenApiPlugin::new());
    #[cfg(feature = "rpc-mcp")]
    let builder = builder.plugin(kxed::plugins::rpc::mcp::McpPlugin::new());

    let app = TestApp::start(builder).await.expect("start");
    let user = app.acting_as(AuthPrincipal::new("42")).await;

    let pong: Value = app
        .post_json("/_rpc/login_proc_it.ping", &json!({}))
        .await
        .assert_status(200)
        .json();
    assert_eq!(pong, json!("pong"));

    // 未启用 with_accounts() 时匿名请求不再被豁免门禁，已登录或直接调用一律 404。
    app.post_json(
        "/_rpc/auth.login",
        &json!({ "username": "alice", "password": "secret" }),
    )
    .await
    .assert_status(401);
    user.post_json(
        "/_rpc/auth.login",
        &json!({ "username": "alice", "password": "secret" }),
    )
    .await
    .assert_status(404);
    user.post_json(
        "/_rpc/auth.login_two_factor",
        &json!({ "challenge": "c", "code": "123456" }),
    )
    .await
    .assert_status(404);

    let direct = app
        .call(
            "auth.login",
            json!({ "username": "alice", "password": "secret" }),
        )
        .await
        .expect_err("auth.login must be hidden without with_accounts()");
    assert_eq!(direct.status(), StatusCode::NOT_FOUND);

    let described: Value = user.get("/_rpc/_describe").await.assert_status(200).json();
    let names = described_names(&described);
    assert!(names.contains(&"login_proc_it.ping"), "{names:?}");
    assert!(!names.contains(&"auth.login"), "{names:?}");
    assert!(!names.contains(&"auth.login_two_factor"), "{names:?}");

    #[cfg(feature = "openapi")]
    {
        let openapi: Value = user.get("/openapi.json").await.assert_status(200).json();
        let paths = openapi["paths"].as_object().expect("openapi paths");
        assert!(paths.contains_key("/_rpc/login_proc_it.ping"), "{paths:?}");
        assert!(paths["/_rpc/task.status"]["post"].is_object(), "{paths:?}");
        assert!(paths["/_rpc/task.cancel"]["post"].is_object(), "{paths:?}");
        assert!(!paths.contains_key("/_rpc/auth.login"), "{paths:?}");
        assert!(
            !paths.contains_key("/_rpc/auth.login_two_factor"),
            "{paths:?}"
        );
    }

    #[cfg(feature = "rpc-mcp")]
    {
        let reply: Value = user
            .post_json(
                "/mcp",
                &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
            )
            .await
            .assert_status(200)
            .json();
        let tools: Vec<&str> = reply["result"]["tools"]
            .as_array()
            .expect("mcp tools")
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert!(tools.contains(&"login_proc_it.ping"), "{tools:?}");
        assert!(!tools.contains(&"auth.login"), "{tools:?}");
        assert!(!tools.contains(&"auth.login_two_factor"), "{tools:?}");

        let invoked: Value = user
            .post_json(
                "/mcp",
                &json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": {
                        "name": "auth.login",
                        "arguments": { "username": "alice", "password": "secret" },
                    },
                }),
            )
            .await
            .assert_status(200)
            .json();
        assert_eq!(invoked["result"]["isError"], json!(true), "{invoked}");
    }

    app.shutdown().await.unwrap();
}
