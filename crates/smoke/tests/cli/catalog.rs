//! `event list` 与 `routes` 离线列出编进 binary 的声明，监听归属按 management 是否分离判定，plugin 路由随 owner 出现。

use crate::support::{
    cli, cli_with, cli_without, rows, Workdir, EVENT, PROBE_ENV, ROUTE_PROBE, ROUTE_SETTLE,
    ROUTE_WS,
};
use kxed::serde_json::{json, Value};

const MANAGEMENT: &str = "KXED__SERVER__MANAGEMENT__BIND";

fn route<'a>(table: &'a Value, path: &str) -> Option<&'a Value> {
    rows(table).iter().find(|row| row["path"] == path)
}

#[test]
fn event_list_shows_every_delivery_of_a_subscribed_event() {
    let work = Workdir::create();
    let listed = cli(&work, &["event", "list", "--json"]);
    listed.expect_code(0);
    let listed = listed.json();
    let settled: Vec<&Value> = rows(&listed)
        .iter()
        .filter(|row| row["event"] == EVENT)
        .collect();
    let mut deliveries: Vec<&str> = settled
        .iter()
        .map(|row| row["delivery"].as_str().expect("delivery"))
        .collect();
    deliveries.sort_unstable();
    assert_eq!(deliveries, ["durable", "every_process", "once"], "{listed}");
    for row in &settled {
        assert!(row["subscriber"].is_string(), "{row}");
        assert_eq!(
            row["durable_name"].is_string(),
            row["delivery"] == "durable",
            "{row}"
        );
    }
    assert!(!work.path().join("tasks.sqlite").exists());
}

#[test]
fn routes_lists_application_ws_and_reserved_paths_on_their_listeners() {
    let work = Workdir::create();
    let listed = cli(&work, &["routes", "--json"]);
    listed.expect_code(0);
    let listed = listed.json();
    assert_eq!(
        listed["unlisted_plugins"],
        json!([]),
        "every plugin of this app has an instance: {listed}"
    );
    assert_eq!(
        listed["unexpanded_mounts"],
        json!([]),
        "the app registers its routes with Router::group, so each one is listed: {listed}"
    );

    let hi = route(&listed, "/hi").expect("/hi is listed");
    assert_eq!(hi["method"], json!(["GET"]), "{listed}");
    assert_eq!(hi["kind"], "http", "{listed}");
    assert_eq!(hi["source"], "app", "{listed}");
    assert_eq!(hi["listener"], "http", "{listed}");
    let settle = route(&listed, ROUTE_SETTLE).expect("the submit route is listed");
    assert_eq!(settle["method"], json!(["POST"]), "{listed}");
    let ws = route(&listed, ROUTE_WS).expect("the ws route is listed");
    assert_eq!(ws["kind"], "ws", "{listed}");
    assert!(
        route(&listed, ROUTE_PROBE).is_none(),
        "ProbePlugin is not registered: {listed}"
    );
    for reserved in ["/healthz", "/readyz", "/metrics", "/stat"] {
        let row =
            route(&listed, reserved).unwrap_or_else(|| panic!("{reserved} is listed: {listed}"));
        assert_eq!(row["listener"], "management", "{reserved}: {listed}");
        assert_eq!(row["source"], "kxed", "{reserved}: {listed}");
    }

    let shared = cli_without(&work, &["routes", "--json"], &[MANAGEMENT]);
    shared.expect_code(0);
    let shared = shared.json();
    let healthz = route(&shared, "/healthz").expect("/healthz is listed");
    assert_eq!(healthz["listener"], "http", "{shared}");
    assert!(
        route(&shared, "/stat").is_none(),
        "/stat exists only on a separate management listener: {shared}"
    );

    let prefixed = cli(&work, &["routes", "--path", "/smoke", "--json"]);
    prefixed.expect_code(0);
    let prefixed = prefixed.json();
    assert!(!rows(&prefixed).is_empty(), "{prefixed}");
    assert!(
        rows(&prefixed).iter().all(|row| row["path"]
            .as_str()
            .is_some_and(|path| path.starts_with("/smoke"))),
        "{prefixed}"
    );

    let probed = cli_with(&work, &["routes", "--json"], &[(PROBE_ENV, "1")]);
    probed.expect_code(0);
    let probed = probed.json();
    let probe = route(&probed, ROUTE_PROBE).expect("the declared plugin route is listed");
    assert_eq!(probe["method"], json!(["GET"]), "{probed}");
    assert_eq!(probe["source"], "ProbePlugin", "{probed}");
    assert!(!work.path().join("tasks.sqlite").exists());
}
