use super::acme_dns::{
    Dns01Client, Dns01Config, DnsProvider, candidate_zones, challenge_fqdn, group_dns01_challenges,
};
use crate::server::RuntimeConfig;
use kxed_core::ConfigLoader;
use kxed_core::http::Router;
use kxed_core::http::extract::Json;
use kxed_core::http::extract::{Path, Query, State};
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_core::http::{delete, get, post};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn load_server_toml(toml: &str) -> Result<RuntimeConfig, String> {
    let root = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(root.path().join("config/server.toml"), toml).unwrap();
    let repo = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .expect("load repo");
    RuntimeConfig::from_repository(repo).map_err(|e| e.to_string())
}

async fn spawn_mock_server(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        let _ = crate::protocol::http::serve_router(listener, app).await;
    });
    addr
}

#[derive(Default)]
struct CfMockState {
    zone_queries: Mutex<Vec<String>>,
    records: Mutex<Vec<Value>>,
    writes: Mutex<Vec<Value>>,
    seq: Mutex<u32>,
}

fn cf_auth(headers: &HeaderMap) -> Option<String> {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

fn cf_unauthorized() -> (StatusCode, Json<Value>) {
    (
        StatusCode::UNAUTHORIZED,
        Json(
            json!({ "success": false, "result": null, "errors": [{ "code": 10000, "message": "auth error" }] }),
        ),
    )
}

async fn cf_list_zones(
    State(state): State<Arc<CfMockState>>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    if cf_auth(&headers).as_deref() != Some("Bearer cf-secret-token") {
        return cf_unauthorized();
    }
    let name = query.get("name").cloned().unwrap_or_default();
    state.zone_queries.lock().unwrap().push(name.clone());
    let result = if name == "example.com" {
        json!([{ "id": "zone-123" }])
    } else {
        json!([])
    };
    (
        StatusCode::OK,
        Json(json!({ "success": true, "result": result, "errors": [] })),
    )
}

async fn cf_list_records(
    State(state): State<Arc<CfMockState>>,
    Path(_zone_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    if cf_auth(&headers).as_deref() != Some("Bearer cf-secret-token") {
        return cf_unauthorized();
    }
    let name = query.get("name").cloned().unwrap_or_default();
    let records: Vec<Value> = state
        .records
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r["name"] == name)
        .cloned()
        .collect();
    (
        StatusCode::OK,
        Json(json!({ "success": true, "result": records, "errors": [] })),
    )
}

async fn cf_create_record(
    State(state): State<Arc<CfMockState>>,
    Path(_zone_id): Path<String>,
    headers: HeaderMap,
    Json(mut body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if cf_auth(&headers).as_deref() != Some("Bearer cf-secret-token") {
        return cf_unauthorized();
    }
    let id = {
        let mut seq = state.seq.lock().unwrap();
        *seq += 1;
        format!("rec-{seq}")
    };
    body["id"] = json!(id);
    state.writes.lock().unwrap().push(body.clone());
    state.records.lock().unwrap().push(body);
    (
        StatusCode::OK,
        Json(json!({ "success": true, "result": { "id": id }, "errors": [] })),
    )
}

async fn cf_list_then_delete_record(
    State(state): State<Arc<CfMockState>>,
    Path((_zone_id, rec_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> (StatusCode, Json<Value>) {
    if cf_auth(&headers).as_deref() != Some("Bearer cf-secret-token") {
        return cf_unauthorized();
    }
    let removed: Vec<Value> = {
        let mut records = state.records.lock().unwrap();
        let (gone, keep): (Vec<Value>, Vec<Value>) =
            records.drain(..).partition(|r| r["id"] == rec_id.as_str());
        *records = keep;
        gone
    };
    if let Some(record) = removed.first() {
        state
            .writes
            .lock()
            .unwrap()
            .push(json!({ "deleted": record }));
    }
    (
        StatusCode::OK,
        Json(json!({ "success": true, "result": { "id": rec_id }, "errors": [] })),
    )
}

#[tokio::test]
async fn cloudflare_dns01_auto_zone_present_and_cleanup() {
    let state = Arc::new(CfMockState::default());
    let app = Router::new()
        .route("/zones", get(cf_list_zones))
        .route(
            "/zones/{zone_id}/dns_records",
            get(cf_list_records).post(cf_create_record),
        )
        .route(
            "/zones/{zone_id}/dns_records/{rec_id}",
            delete(cf_list_then_delete_record),
        )
        .with_state(state.clone());
    let addr = spawn_mock_server(app).await;

    let config = Dns01Config {
        provider: DnsProvider::Cloudflare,
        api_token: Some("cf-secret-token".into()),
        zone_id: None,
        api_base_url: Some(format!("http://{addr}")),
        webhook_url: None,
        #[cfg(feature = "tls-acme-route53")]
        aws_access_key_id: None,
        #[cfg(feature = "tls-acme-route53")]
        aws_secret_access_key: None,
        #[cfg(feature = "tls-acme-route53")]
        aws_session_token: None,
        #[cfg(feature = "tls-acme-route53")]
        aws_region: None,
        #[cfg(feature = "tls-acme-route53")]
        change_poll_interval: None,
        propagation_wait: Duration::ZERO,
    };
    let debug_str = format!("{config:?}");
    assert!(!debug_str.contains("cf-secret-token"), "{debug_str}");

    let client = Dns01Client::new(config).expect("client");
    let record = client
        .present("*.sub.example.com", "digest-val-1")
        .await
        .expect("present");
    assert_eq!(record.fqdn, "_acme-challenge.sub.example.com");
    assert_eq!(
        state.zone_queries.lock().unwrap()[..3],
        [
            "_acme-challenge.sub.example.com",
            "sub.example.com",
            "example.com"
        ]
    );

    let created = state.writes.lock().unwrap().clone();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0]["type"], "TXT");
    assert_eq!(created[0]["name"], "_acme-challenge.sub.example.com");
    assert_eq!(created[0]["content"], "digest-val-1");
    assert_eq!(created[0]["comment"], "kxed-acme");
    assert!(
        state
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|r| r["id"] != "rec-2")
    );

    client.cleanup(&record).await.expect("cleanup");
    let writes = state.writes.lock().unwrap().clone();
    assert_eq!(writes.len(), 2);
    assert_eq!(writes[1]["deleted"]["content"], "digest-val-1");
    assert!(state.records.lock().unwrap().is_empty());
}

#[derive(Default)]
struct WebhookMockState {
    calls: Mutex<Vec<(Option<String>, Value)>>,
    fail: Mutex<bool>,
}

async fn webhook_handler(
    State(state): State<Arc<WebhookMockState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> StatusCode {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    state.calls.lock().unwrap().push((auth, body));
    if *state.fail.lock().unwrap() {
        StatusCode::INTERNAL_SERVER_ERROR
    } else {
        StatusCode::OK
    }
}

#[tokio::test]
async fn webhook_dns01_present_cleanup_and_bearer_auth() {
    let state = Arc::new(WebhookMockState::default());
    let app = Router::new()
        .route("/hook", post(webhook_handler))
        .with_state(state.clone());
    let addr = spawn_mock_server(app).await;

    let client = Dns01Client::new(Dns01Config {
        provider: DnsProvider::Webhook,
        api_token: Some("hook-secret-xyz".into()),
        zone_id: None,
        api_base_url: None,
        webhook_url: Some(format!("http://{addr}/hook")),
        #[cfg(feature = "tls-acme-route53")]
        aws_access_key_id: None,
        #[cfg(feature = "tls-acme-route53")]
        aws_secret_access_key: None,
        #[cfg(feature = "tls-acme-route53")]
        aws_session_token: None,
        #[cfg(feature = "tls-acme-route53")]
        aws_region: None,
        #[cfg(feature = "tls-acme-route53")]
        change_poll_interval: None,
        propagation_wait: Duration::ZERO,
    })
    .expect("client");

    let record = client
        .present("*.example.com", "digest-val-2")
        .await
        .expect("present");
    client.cleanup(&record).await.expect("cleanup");

    let calls = state.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0.as_deref(), Some("Bearer hook-secret-xyz"));
    assert_eq!(
        calls[0].1,
        json!({
            "action": "present",
            "domain": "*.example.com",
            "fqdn": "_acme-challenge.example.com",
            "value": "digest-val-2"
        })
    );
    assert_eq!(calls[1].0.as_deref(), Some("Bearer hook-secret-xyz"));
    assert_eq!(
        calls[1].1,
        json!({
            "action": "cleanup",
            "domain": "*.example.com",
            "fqdn": "_acme-challenge.example.com",
            "value": "digest-val-2"
        })
    );

    *state.fail.lock().unwrap() = true;
    let err = client
        .present("example.com", "digest-val-3")
        .await
        .expect_err("must fail on 500");
    assert!(err.contains("500"), "{err}");
    assert!(!err.contains("hook-secret-xyz"), "{err}");
}

#[test]
fn fqdn_and_candidate_zones_strip_wildcard() {
    assert_eq!(
        challenge_fqdn("*.Example.COM."),
        "_acme-challenge.example.com"
    );
    assert_eq!(
        challenge_fqdn("api.example.com"),
        "_acme-challenge.api.example.com"
    );
    assert_eq!(
        candidate_zones("*.a.b.example.com"),
        vec!["a.b.example.com", "b.example.com", "example.com"]
    );
    assert_eq!(candidate_zones("*.example.com"), vec!["example.com"]);

    let groups = group_dns01_challenges(&[
        ("example.com".into(), "val-apex".into()),
        ("*.example.com".into(), "val-wild".into()),
        ("api.example.com".into(), "val-api".into()),
        ("EXAMPLE.COM.".into(), "val-apex".into()),
    ]);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].fqdn, "_acme-challenge.api.example.com");
    assert_eq!(groups[0].values, vec!["val-api"]);
    assert_eq!(groups[1].fqdn, "_acme-challenge.example.com");
    assert_eq!(groups[1].domains, vec!["example.com", "*.example.com"]);
    assert_eq!(groups[1].values, vec!["val-apex", "val-wild"]);
}

#[test]
fn acme_dns01_config_validation_and_http01_wildcard_rejection() {
    let http01_wild = load_server_toml(
        "[tls]\nenabled = true\nhttp_redirect_bind = \"0.0.0.0:80\"\n[tls.acme]\nenabled = true\nchallenge = \"http-01\"\ndomains = [\"*.example.com\"]\n",
    )
    .err()
    .expect("http-01 must reject wildcard");
    assert!(http01_wild.contains("dns-01"), "{http01_wild}");

    let dns01_ok = load_server_toml(
        "[tls]\nenabled = true\n[tls.acme]\nenabled = true\nchallenge = \"dns-01\"\ndomains = [\"example.com\", \"*.example.com\"]\n[tls.acme.dns]\nprovider = \"cloudflare\"\napi_token = \"cf-tok\"\npropagation_wait = \"0s\"\n",
    )
    .expect("dns-01 wildcard without http_redirect_bind must pass");
    let tls = dns01_ok.into_parts().server.serve.tls.expect("tls");
    assert!(tls.http_redirect_bind.is_none());
    let acme = tls.acme.expect("acme");
    assert!(acme.challenge.is_dns01());
    assert_eq!(acme.domains, vec!["example.com", "*.example.com"]);
    let dns = acme.dns.expect("dns");
    assert!(dns.provider.is_cloudflare());
    assert!(!format!("{dns:?}").contains("cf-tok"));

    let missing_provider = load_server_toml(
        "[tls]\nenabled = true\n[tls.acme]\nenabled = true\nchallenge = \"dns-01\"\ndomains = [\"*.example.com\"]\n",
    )
    .err()
    .expect("dns-01 missing provider must fail");
    assert!(missing_provider.contains("provider"), "{missing_provider}");

    let missing_cf_token = load_server_toml(
        "[tls]\nenabled = true\n[tls.acme]\nenabled = true\nchallenge = \"dns-01\"\ndomains = [\"*.example.com\"]\n[tls.acme.dns]\nprovider = \"cloudflare\"\n",
    )
    .err()
    .expect("cloudflare missing api_token must fail");
    assert!(missing_cf_token.contains("api_token"), "{missing_cf_token}");

    let bad_webhook = load_server_toml(
        "[tls]\nenabled = true\n[tls.acme]\nenabled = true\nchallenge = \"dns-01\"\ndomains = [\"*.example.com\"]\n[tls.acme.dns]\nprovider = \"webhook\"\nwebhook_url = \"ftp://hook.example.com\"\n",
    )
    .err()
    .expect("webhook non-http url must fail");
    assert!(bad_webhook.contains("webhook_url"), "{bad_webhook}");

    let webhook_ok = load_server_toml(
        "[tls]\nenabled = true\n[tls.acme]\nenabled = true\nchallenge = \"dns-01\"\ndomains = [\"*.example.com\"]\n[tls.acme.dns]\nprovider = \"webhook\"\nwebhook_url = \"https://hook.example.com/dns\"\npropagation_wait = \"5m\"\n",
    )
    .expect("valid webhook dns-01 must pass");
    assert_eq!(
        webhook_ok
            .into_parts()
            .server
            .serve
            .tls
            .unwrap()
            .acme
            .unwrap()
            .dns
            .unwrap()
            .propagation_wait,
        Duration::from_secs(300)
    );
}
