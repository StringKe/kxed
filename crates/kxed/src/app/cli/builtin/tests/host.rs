//! `./app routes` 的 Host 列展示、配置键解析与禁用行为测试。

use super::super::about::ABOUT;
use super::super::routes::ROUTES;
use super::{call, json_of};
use crate::app::cli::exit::CONFIG_CODE;
use crate::app::config_check_tests::runtime_with;
use crate::protocol::{Ws, get, post};
use crate::{App, AppErr};
use kxed_core::command::{Output, ParsedArgs};
use serde_json::{Value, json};

#[tokio::test]
async fn routes_lists_host_column_in_table_and_json_when_host_routes_exist() {
    let app = || {
        App::new()
            .config(runtime_with(&[(
                "routing.ingest_host",
                json!("INGEST.EXAMPLE.COM"),
            )]))
            .routes(|router| {
                router
                    .get("/health", || async { "default" })
                    .host("admin.example.com", |admin| {
                        admin.route("/health", get(|| async { "admin" }).name("admin.health"));
                    })
                    .host_from_config("routing.ingest_host", |ingest| {
                        ingest
                            .route("/sa", post(|| async { "ok" }).name("ingest.sa"))
                            .get("/health", || async { "ingest" });
                    });
            })
    };

    let Output::Table(table) = call(&ROUTES, app(), ParsedArgs::new()).await.output else {
        panic!("routes renders a table in text mode");
    };
    assert_eq!(
        table.columns(),
        [
            "method", "path", "name", "kind", "source", "listener", "host"
        ]
    );
    let health_rows: Vec<(String, String)> = table
        .rows()
        .iter()
        .filter(|row| row[1].text() == "/health")
        .map(|row| (row[2].text(), row[6].text()))
        .collect();
    assert_eq!(
        health_rows,
        [
            ("-".to_owned(), "-".to_owned()),
            ("admin.health".to_owned(), "admin.example.com".to_owned()),
            ("-".to_owned(), "ingest.example.com".to_owned()),
        ]
    );

    let mut json_args = ParsedArgs::new();
    json_args.set_flag("json");
    json_args.push("path", "/sa");
    let document = json_of(&ROUTES, app(), json_args).await;
    assert_eq!(
        document["items"],
        json!([{
            "method": ["POST"],
            "path": "/sa",
            "name": "ingest.sa",
            "kind": "http",
            "source": "app",
            "listener": "http",
            "host": "ingest.example.com"
        }])
    );
}

#[tokio::test]
async fn routes_hides_disabled_config_hosts_and_keeps_legacy_schema_without_hosts() {
    let disabled_app = || {
        App::new()
            .config(runtime_with(&[("routing.ingest_host", json!(""))]))
            .routes(|router| {
                router.get("/open", || async { "open" }).host_from_config(
                    "routing.ingest_host",
                    |ingest| {
                        ingest.post("/sa", || async { "disabled" });
                    },
                );
            })
    };

    let Output::Table(table) = call(&ROUTES, disabled_app(), ParsedArgs::new())
        .await
        .output
    else {
        panic!("routes renders a table in text mode");
    };
    assert_eq!(
        table.columns(),
        ["method", "path", "name", "kind", "source", "listener"]
    );
    let mut json_args = ParsedArgs::new();
    json_args.set_flag("json");
    let document = json_of(&ROUTES, disabled_app(), json_args).await;
    let items = document["items"].as_array().expect("items array");
    assert!(items.iter().all(|row| row["path"] != "/sa"), "{document}");
    let open = items
        .iter()
        .find(|row| row["path"] == "/open")
        .expect("/open row");
    assert!(open.get("host").is_none(), "{open}");
}

#[tokio::test]
async fn routes_fails_with_config_code_when_host_config_key_is_missing_or_invalid() {
    let missing = App::new().config(runtime_with(&[])).routes(|router| {
        router.host_from_config("routing.ingest_host", |ingest| {
            ingest.post("/sa", || async { "ok" });
        });
    });
    let error = (ROUTES.run)(missing, ParsedArgs::new())
        .await
        .err()
        .expect("missing key fails routes");
    assert_eq!(error.code(), Some(CONFIG_CODE));
    assert!(error.to_string().contains("routing.ingest_host"), "{error}");

    let invalid = App::new()
        .config(runtime_with(&[(
            "routing.ingest_host",
            json!("https://ingest.example.com/bad"),
        )]))
        .routes(|router| {
            router.host_from_config("routing.ingest_host", |ingest| {
                ingest.post("/sa", || async { "ok" });
            });
        });
    let error = (ROUTES.run)(invalid, ParsedArgs::new())
        .await
        .err()
        .expect("invalid host fails routes");
    assert_eq!(error.code(), Some(CONFIG_CODE));
}

#[tokio::test]
async fn host_websocket_routes_activate_separate_ws_listener_in_about_and_routes() {
    let build = || {
        App::new()
            .config(runtime_with(&[(
                "server.websocket.bind",
                json!("127.0.0.1:0"),
            )]))
            .routes(|router| {
                router.host("ws.example.com", |host| {
                    host.ws("/stream", |_: Ws| async { Ok::<(), AppErr>(()) });
                });
            })
    };
    let about = json_of(&ABOUT, build(), ParsedArgs::new()).await;
    assert_eq!(about["ws"], "127.0.0.1:0", "{about}");

    let mut json_args = ParsedArgs::new();
    json_args.set_flag("json");
    let document = json_of(&ROUTES, build(), json_args).await;
    let stream = document["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|row| row["path"] == "/stream")
        .expect("/stream row");
    assert_eq!(stream["listener"], Value::String("ws".to_owned()));
    assert_eq!(stream["host"], Value::String("ws.example.com".to_owned()));
}
