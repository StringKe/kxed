use super::run;
use crate::openapi::PATH;
use kxed::axum::http::Method;
use kxed::serde_json::Value;
use std::collections::BTreeSet;

/// 本应用的 HTTP 路由。未声明用户 procedure 且未启用内建账户接口时，OpenAPI 文档不投影 `/_rpc` 路径。
const DOCUMENTED: [(&str, &str); 23] = [
    ("/", "get"),
    ("/audit", "post"),
    ("/audit/{action}", "get"),
    ("/broadcast/{topic}", "post"),
    ("/compute", "post"),
    ("/cron/tick", "post"),
    ("/cron/{id}", "delete"),
    ("/cron/{id}/runs", "get"),
    ("/jobs/{uid}", "post"),
    ("/plugins", "get"),
    ("/notify/{subject}", "post"),
    ("/notify/{subject}", "get"),
    ("/push/{uid}", "post"),
    ("/rates/usd", "get"),
    ("/reports", "get"),
    ("/reports/{id}", "get"),
    ("/rooms/{room}", "get"),
    ("/rooms/{room}/reconcile", "post"),
    ("/rooms/{room}/score", "post"),
    ("/tasks/sleep", "post"),
    ("/tasks/{id}", "delete"),
    ("/tasks/{id}", "get"),
    ("/tasks/{id}/result", "get"),
];

#[test]
fn the_openapi_document_is_served_anonymously_and_covers_every_http_route() {
    run(|running| async move {
        let response = running.get_json(PATH).await;
        response.assert_status(200);
        let served: Value = response.json();
        for (path, item) in served["paths"].as_object().unwrap() {
            if !path.starts_with("/_rpc/") {
                assert!(
                    item.to_string().is_ascii(),
                    "handler rustdoc leaked into {path}"
                );
            }
        }
        assert_eq!(served["info"]["title"], "kxed full backend");
        assert_eq!(
            served["security"],
            kxed::serde_json::json!([{ "operator_jwt": [] }])
        );
        let tags = served["tags"].as_array().unwrap();
        assert!(
            tags.iter().any(|tag| tag["name"] == "residents"),
            "{tags:?}"
        );

        let rpc_paths: Vec<&String> = served["paths"]
            .as_object()
            .unwrap()
            .keys()
            .filter(|path| path.starts_with("/_rpc/"))
            .collect();
        assert!(
            rpc_paths.is_empty(),
            "without user procedures or AuthPlugin::with_accounts(), /_rpc paths stay absent: {rpc_paths:?}"
        );
        let operations: BTreeSet<(String, String)> = served["paths"]
            .as_object()
            .unwrap()
            .iter()
            .flat_map(|(path, item)| {
                item.as_object()
                    .unwrap()
                    .keys()
                    .map(move |method| (path.clone(), method.clone()))
            })
            .collect();
        let expected = DOCUMENTED
            .iter()
            .map(|(path, method)| (path.to_string(), method.to_string()))
            .collect();
        assert_eq!(operations, expected);
        assert_eq!(
            served["paths"]["/plugins"]["get"]["security"],
            kxed::serde_json::json!([{}])
        );
        assert_eq!(
            served["components"]["securitySchemes"]["operator_jwt"]["scheme"],
            "bearer"
        );
        running.shutdown().await.unwrap();
    });
}

/// 文档里的每个操作都挂在真实路由上：匿名请求得到鉴权拒绝或业务结果，而不是 404/405。
#[test]
fn every_documented_operation_is_routed() {
    run(|running| async move {
        for (path, method) in DOCUMENTED {
            let concrete = path
                .replace("{topic}", "lobby")
                .replace("{action}", "probe")
                .replace("{id}", "x")
                .replace("{uid}", "1001")
                .replace("{room}", "alpha");
            let method = Method::from_bytes(method.to_ascii_uppercase().as_bytes()).unwrap();
            let status = running.request(method.clone(), &concrete).await.status();
            assert!(![404, 405].contains(&status), "{method} {path}: {status}");
        }
        running.shutdown().await.unwrap();
    });
}
