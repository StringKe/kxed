use super::{json, started, Client, Value};
use kxed::prelude::*;

fn default_ws_page() -> u32 {
    9
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate, ToSchema)]
pub struct WsFilter {
    #[serde(default = "default_ws_page")]
    #[garde(range(min = 1))]
    pub page: u32,
    #[serde(default)]
    #[garde(skip)]
    pub tag: Option<String>,
}

#[query(name = "ws_it.filter", public)]
async fn ws_filter(_ctx: &AppCtx, input: WsFilter) -> Result<WsFilter, AppErr> {
    Ok(input)
}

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_authenticates_before_decoding_missing_input() {
    let (running, addr, token) = started().await;
    let mut anon = Client::anonymous(addr).await;
    for (corr, frame) in [
        (
            1,
            json!({ "corr": 1, "kind": "call", "name": "ws_it.echo" }),
        ),
        (
            2,
            json!({ "corr": 2, "kind": "call", "name": "ws_it.echo", "input": {} }),
        ),
        (
            3,
            json!({ "corr": 3, "kind": "call", "name": "ws_it.echo", "input": { "text": "ok" } }),
        ),
    ] {
        anon.send(frame).await;
        let err = anon.next_frame().await;
        assert_eq!(err["corr"], corr, "{err}");
        assert_eq!(err["kind"], "error", "{err}");
        assert_eq!(err["payload"]["status"], 401, "{err}");
    }

    let mut authed = Client::with_bearer(addr, &token).await;
    authed
        .send(json!({ "corr": 1, "kind": "call", "name": "ws_it.echo", "input": {} }))
        .await;
    let bad = authed.next_frame().await;
    assert_eq!(bad["kind"], "error", "{bad}");
    assert_eq!(bad["payload"]["status"], 400, "{bad}");
    assert_eq!(bad["payload"]["error"], "invalid_json", "{bad}");

    authed.corr = 2;
    assert_eq!(
        authed
            .call_value("ws_it.echo", json!({ "text": "ok" }))
            .await,
        "ok"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_omitted_input_fills_optional_struct_defaults_and_rejects_arrays() {
    let (running, addr, _) = started().await;
    let mut client = Client::anonymous(addr).await;
    let expected = json!({ "page": 9, "tag": null });

    for (corr, frame) in [
        (
            1,
            json!({ "corr": 1, "kind": "call", "name": "ws_it.filter" }),
        ),
        (
            2,
            json!({ "corr": 2, "kind": "call", "name": "ws_it.filter", "input": {} }),
        ),
    ] {
        client.send(frame).await;
        let item = client.next_frame().await;
        assert_eq!(item["corr"], corr, "{item}");
        assert_eq!(item["kind"], "item", "{item}");
        assert_eq!(item["payload"], expected, "{item}");
        let done = client.next_frame().await;
        assert_eq!(done["kind"], "done", "{done}");
    }

    for (corr, bad_input) in [(3, Value::Null), (4, json!(["not-a-number"]))] {
        client
            .send(
                json!({ "corr": corr, "kind": "call", "name": "ws_it.filter", "input": bad_input }),
            )
            .await;
        let err = client.next_frame().await;
        assert_eq!(err["corr"], corr, "{err}");
        assert_eq!(err["kind"], "error", "{err}");
        assert_eq!(err["payload"]["status"], 400, "{err}");
        assert_eq!(err["payload"]["error"], "invalid_json", "{err}");
    }
    running.shutdown().await.unwrap();
}
