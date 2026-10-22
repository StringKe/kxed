//! 编译出的 binary 自带 `routes` 命令：gRPC service 与业务 HTTP 路由在同一张表里，每个 service 一行。

use kxed::serde_json::{json, Value};
use std::process::Command;

#[test]
fn routes_lists_the_greeter_service_next_to_the_http_routes() {
    let output = Command::new(env!("CARGO_BIN_EXE_kxed-example-grpc"))
        .args(["routes", "--json"])
        .output()
        .expect("run the routes command");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    let document: Value = kxed::serde_json::from_slice(&output.stdout).expect("one JSON document");
    let rows = document["items"].as_array().expect("route rows");
    let row = |path: &str| rows.iter().find(|row| row["path"] == path).cloned();
    let greeter = row("/kxed.example.greeter.Greeter/*").expect("the Greeter service row");
    assert_eq!(
        (&greeter["method"], &greeter["kind"], &greeter["source"]),
        (&json!(["POST"]), &json!("grpc"), &json!("app"))
    );
    assert_eq!(row("/").expect("the HTTP index row")["kind"], "http");
    assert_eq!(document["unexpanded_mounts"], json!([]), "{document}");
}
