//! `routes --json` 在公网角色与纯 background worker 角色下的暴露面一致性测试。

use super::super::routes::ROUTES;
use super::{json_of, rows_at};
use crate::app::config_check_tests::runtime_with;
use crate::protocol::Ws;
use crate::{App, AppErr};
use kxed_core::command::ParsedArgs;
use serde_json::json;
use std::net::SocketAddr;

struct MixedPlugin;

impl crate::plugin::Plugin for MixedPlugin {
    fn routes(
        &self,
        _: &kxed_core::ConfigRepository,
    ) -> Result<Vec<kxed_core::command::RouteInfo>, crate::plugin::PluginError> {
        Ok(vec![
            kxed_core::command::RouteInfo::http([axum::http::Method::GET], "/plugin-public"),
            kxed_core::command::RouteInfo::management([axum::http::Method::GET], "/plugin-mgmt"),
        ])
    }
}

#[tokio::test]
async fn routes_lists_management_drain_tasks_and_public_routes_when_public_enabled() {
    let management: SocketAddr = "127.0.0.1:0".parse().expect("addr");
    let app = App::new()
        .config(runtime_with(&[]))
        .management_bind(management)
        .plugin(MixedPlugin)
        .routes(|router| {
            router
                .get("/a", || async { "a" })
                .ws("/live", |_: Ws| async { Ok::<(), AppErr>(()) });
        });
    let table = json_of(&ROUTES, app, ParsedArgs::new()).await;
    assert_eq!(rows_at(&table, "/a").len(), 1, "{table}");
    assert_eq!(rows_at(&table, "/live").len(), 1, "{table}");
    assert_eq!(rows_at(&table, "/plugin-public").len(), 1, "{table}");
    assert_eq!(rows_at(&table, "/plugin-mgmt")[0]["listener"], "management");
    assert_eq!(rows_at(&table, "/stat")[0]["listener"], "management");
    let drain = rows_at(&table, "/drain/tasks");
    assert_eq!(drain.len(), 1, "{table}");
    assert_eq!(drain[0]["listener"], "management");
    assert_eq!(drain[0]["method"], json!(["GET", "POST", "DELETE"]));
    let resume = rows_at(&table, "/drain/tasks/resume");
    assert_eq!(resume.len(), 1, "{table}");
    assert_eq!(resume[0]["listener"], "management");
    assert_eq!(resume[0]["method"], json!(["POST"]));
}

#[tokio::test]
async fn routes_hides_business_routes_when_public_connections_are_disabled() {
    let management: SocketAddr = "127.0.0.1:0".parse().expect("addr");
    let app = App::new()
        .config(runtime_with(&[("server.public.enabled", json!(false))]))
        .management_bind(management)
        .plugin(MixedPlugin)
        .routes(|router| {
            router
                .get("/a", || async { "a" })
                .ws("/live", |_: Ws| async { Ok::<(), AppErr>(()) });
        });
    let table = json_of(&ROUTES, app, ParsedArgs::new()).await;
    assert!(rows_at(&table, "/a").is_empty(), "{table}");
    assert!(rows_at(&table, "/live").is_empty(), "{table}");
    assert!(rows_at(&table, "/plugin-public").is_empty(), "{table}");
    let mgmt_plugin = rows_at(&table, "/plugin-mgmt");
    assert_eq!(mgmt_plugin.len(), 1, "{table}");
    assert_eq!(mgmt_plugin[0]["listener"], "management");
    let drain = rows_at(&table, "/drain/tasks");
    assert_eq!(drain.len(), 1, "{table}");
    assert_eq!(drain[0]["listener"], "management");
    assert_eq!(drain[0]["method"], json!(["GET", "POST", "DELETE"]));
    let resume = rows_at(&table, "/drain/tasks/resume");
    assert_eq!(resume.len(), 1, "{table}");
    assert_eq!(resume[0]["listener"], "management");
    assert_eq!(resume[0]["method"], json!(["POST"]));
    assert_eq!(rows_at(&table, "/stat")[0]["listener"], "management");
    let probes = rows_at(&table, "/healthz");
    assert_eq!(probes.len(), 2, "{table}");
}
