use super::{json, started, Client, Value};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_explicit_old_version_rejects_a_stream_on_the_same_connection() {
    let (running, addr, token) = started().await;
    let mut client = Client::with_bearer(addr, &token).await;
    client
        .send(json!({ "corr": 1, "kind": "call", "name": "ws_it.ticks", "api_version": 0 }))
        .await;
    let error = client.next_frame().await;
    assert_eq!(error["corr"], 1, "{error}");
    assert_eq!(error["kind"], "error", "{error}");
    assert_eq!(error["payload"]["status"], 426, "{error}");
    assert_eq!(error["payload"]["error"], "rpc_upgrade_required");

    client
        .send(json!({ "corr": 2, "kind": "call", "name": "ws_it.ticks", "api_version": 1 }))
        .await;
    for n in 0..3 {
        let item = client.next_frame().await;
        assert_eq!(item["corr"], 2, "{item}");
        assert_eq!(item["kind"], "item", "{item}");
        assert_eq!(item["payload"]["n"], n);
    }
    let done = client.next_frame().await;
    assert_eq!(done["corr"], 2, "{done}");
    assert_eq!(done["kind"], "done", "{done}");

    client.corr = 3;
    assert_eq!(client.call_value("ws_it.ping", Value::Null).await, "pong");
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_procedure_still_checks_the_api_version() {
    let (running, addr, _) = started().await;
    let mut client = Client::anonymous(addr).await;
    for (corr, version, status, code) in [
        (1, Some(0), 426, "rpc_upgrade_required"),
        (2, Some(1), 404, "not_found"),
        (3, None, 404, "not_found"),
    ] {
        let mut call = json!({ "corr": corr, "kind": "call", "name": "ws_it.removed" });
        if let Some(version) = version {
            call["api_version"] = json!(version);
        }
        client.send(call).await;
        let error = client.next_frame().await;
        assert_eq!(error["corr"], corr, "{error}");
        assert_eq!(error["kind"], "error", "{error}");
        assert_eq!(error["payload"]["status"], status, "{error}");
        assert_eq!(error["payload"]["error"], code, "{error}");
    }
    running.shutdown().await.unwrap();
}
