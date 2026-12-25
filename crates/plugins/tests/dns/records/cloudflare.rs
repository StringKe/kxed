use super::support::{owner, serve};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, put};
use axum::{Json, Router};
use kxed_plugins::dns::{
    CloudflareConfig, DnsAlias, DnsConflictPolicy, DnsDeleteOutcome, DnsError, DnsRecordClient,
    DnsRecordData, DnsRecordKey, DnsRecordSpec, DnsRecordType, DnsTtl, DnsWriteOutcome,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};

const TOKEN: &str = "cf-secret-token";

#[derive(Default)]
struct State_ {
    records: Mutex<Vec<Value>>,
    writes: Mutex<Vec<String>>,
    zone_queries: Mutex<Vec<String>>,
    seq: Mutex<u32>,
}

type Shared = Arc<State_>;

fn authorized(headers: &HeaderMap) -> bool {
    headers.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {TOKEN}"))
}

fn envelope(result: Value) -> (StatusCode, Json<Value>) {
    (
        StatusCode::OK,
        Json(json!({"success": true, "result": result, "errors": []})),
    )
}

fn denied() -> (StatusCode, Json<Value>) {
    (
        StatusCode::FORBIDDEN,
        Json(json!({"success": false, "errors": [{"code": 10000, "message": "auth error"}]})),
    )
}

async fn zones(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    if !authorized(&headers) {
        return denied();
    }
    let name = q.get("name").cloned().unwrap_or_default();
    s.zone_queries.lock().unwrap().push(name.clone());
    envelope(if name == "example.com" {
        json!([{"id": "zone-1"}])
    } else {
        json!([])
    })
}

async fn list(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    if !authorized(&headers) {
        return denied();
    }
    let name = q.get("name").cloned().unwrap_or_default();
    let found: Vec<Value> = s
        .records
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r["name"] == name)
        .cloned()
        .collect();
    envelope(json!(found))
}

async fn create(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(mut body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if !authorized(&headers) {
        return denied();
    }
    let id = {
        let mut seq = s.seq.lock().unwrap();
        *seq += 1;
        format!("rec-{seq}")
    };
    body["id"] = json!(id);
    s.writes.lock().unwrap().push(format!("POST {id}"));
    s.records.lock().unwrap().push(body);
    envelope(json!({"id": id}))
}

async fn replace(
    State(s): State<Shared>,
    Path((_zone, id)): Path<(String, String)>,
    Json(mut body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    body["id"] = json!(id);
    s.writes.lock().unwrap().push(format!("PUT {id}"));
    let mut records = s.records.lock().unwrap();
    if let Some(slot) = records.iter_mut().find(|r| r["id"] == id) {
        *slot = body;
    }
    envelope(json!({"id": id}))
}

async fn remove(
    State(s): State<Shared>,
    Path((_zone, id)): Path<(String, String)>,
) -> (StatusCode, Json<Value>) {
    s.writes.lock().unwrap().push(format!("DELETE {id}"));
    s.records.lock().unwrap().retain(|r| r["id"] != id);
    envelope(json!({"id": id}))
}

async fn setup() -> (DnsRecordClient, Shared) {
    let state = Shared::default();
    let app = Router::new()
        .route("/zones", get(zones))
        .route("/zones/{zone}/dns_records", get(list).post(create))
        .route(
            "/zones/{zone}/dns_records/{id}",
            put(replace).delete(remove),
        )
        .with_state(state.clone());
    let addr = serve(app).await;
    let client = DnsRecordClient::cloudflare(
        CloudflareConfig::new(TOKEN).with_api_base_url(format!("http://{addr}")),
    )
    .expect("client");
    (client, state)
}

fn a_spec(name: &str, ip: [u8; 4], marker: &str) -> DnsRecordSpec {
    DnsRecordSpec::new(
        name,
        DnsRecordData::A(vec![Ipv4Addr::from(ip)]),
        owner(marker),
    )
}

fn seed_foreign(state: &Shared, name: &str, record_type: &str, content: &str, comment: Value) {
    state.records.lock().unwrap().push(json!({
        "id": "foreign-1", "type": record_type, "name": name, "content": content,
        "ttl": 300, "proxied": false, "comment": comment
    }));
}

#[tokio::test]
async fn creates_owned_record_with_proxied_auto_ttl_and_is_idempotent() {
    let (client, state) = setup().await;
    let spec = a_spec("www.example.com", [203, 0, 113, 7], "gw-websites:42").with_proxied(true);
    assert_eq!(
        client.upsert(&spec).await.unwrap(),
        DnsWriteOutcome::Created
    );
    {
        let records = state.records.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["comment"], "gw-websites:42");
        assert_eq!(records[0]["proxied"], true);
        assert_eq!(records[0]["ttl"], 1);
        assert_eq!(records[0]["content"], "203.0.113.7");
    }
    state.writes.lock().unwrap().clear();
    assert_eq!(
        client.upsert(&spec).await.unwrap(),
        DnsWriteOutcome::Unchanged
    );
    assert!(state.writes.lock().unwrap().is_empty());

    let moved = a_spec("www.example.com", [203, 0, 113, 8], "gw-websites:42")
        .with_ttl(DnsTtl::Seconds(120));
    assert_eq!(
        client.upsert(&moved).await.unwrap(),
        DnsWriteOutcome::Updated
    );
    let records = state.records.lock().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["content"], "203.0.113.8");
    assert_eq!(records[0]["ttl"], 120);
    assert_eq!(records[0]["proxied"], false);
}

#[tokio::test]
async fn foreign_or_unmarked_records_are_never_touched() {
    for comment in [json!("someone-else"), Value::Null] {
        let (client, state) = setup().await;
        seed_foreign(&state, "www.example.com", "A", "198.51.100.1", comment);
        let err = client
            .upsert(&a_spec(
                "www.example.com",
                [203, 0, 113, 7],
                "gw-websites:42",
            ))
            .await
            .unwrap_err();
        assert!(matches!(err, DnsError::Conflict(_)), "{err}");
        assert_eq!(err.code(), "dns_conflict");
        let err = client
            .delete(
                &DnsRecordKey::new("www.example.com", DnsRecordType::A),
                &owner("gw-websites:42"),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, DnsError::Conflict(_)), "{err}");
        assert!(state.writes.lock().unwrap().is_empty());
        assert_eq!(state.records.lock().unwrap()[0]["content"], "198.51.100.1");
    }
}

#[tokio::test]
async fn cname_cannot_replace_or_join_other_types() {
    let (client, state) = setup().await;
    seed_foreign(&state, "app.example.com", "A", "198.51.100.1", Value::Null);
    let cname = DnsRecordSpec::new(
        "app.example.com",
        DnsRecordData::Cname("d111.cloudfront.net".into()),
        owner("gw-websites:42"),
    );
    assert!(matches!(
        client.upsert(&cname).await,
        Err(DnsError::Conflict(_))
    ));
    state.records.lock().unwrap().clear();
    seed_foreign(
        &state,
        "app.example.com",
        "CNAME",
        "other.example.net",
        Value::Null,
    );
    let err = client
        .upsert(&a_spec(
            "app.example.com",
            [203, 0, 113, 7],
            "gw-websites:42",
        ))
        .await
        .unwrap_err();
    assert!(matches!(err, DnsError::Conflict(_)), "{err}");
    assert!(state.writes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn delete_removes_only_owned_records_and_reports_absent() {
    let (client, state) = setup().await;
    let me = owner("gw-websites:42");
    let key = DnsRecordKey::new("www.example.com", DnsRecordType::A);
    assert_eq!(
        client.delete(&key, &me).await.unwrap(),
        DnsDeleteOutcome::Absent
    );
    client
        .upsert(&a_spec(
            "www.example.com",
            [203, 0, 113, 7],
            "gw-websites:42",
        ))
        .await
        .unwrap();
    assert_eq!(
        client.delete(&key, &me).await.unwrap(),
        DnsDeleteOutcome::Deleted
    );
    assert!(state.records.lock().unwrap().is_empty());
}

#[tokio::test]
async fn txt_and_cname_records_round_trip_and_zone_is_discovered() {
    let (client, state) = setup().await;
    let txt = DnsRecordSpec::new(
        "_verify.sub.example.com",
        DnsRecordData::Txt(vec!["token-a".into(), "token-b".into()]),
        owner("gw-websites:42"),
    )
    .with_ttl(DnsTtl::Seconds(60));
    assert_eq!(client.upsert(&txt).await.unwrap(), DnsWriteOutcome::Created);
    assert_eq!(
        client.upsert(&txt).await.unwrap(),
        DnsWriteOutcome::Unchanged
    );
    assert_eq!(state.records.lock().unwrap().len(), 2);
    assert_eq!(
        state.zone_queries.lock().unwrap()[..3],
        ["_verify.sub.example.com", "sub.example.com", "example.com"]
    );
    let cname = DnsRecordSpec::new(
        "cdn.example.com",
        DnsRecordData::Cname("D111.CloudFront.net.".into()),
        owner("gw-websites:42"),
    );
    client.upsert(&cname).await.unwrap();
    assert_eq!(
        client
            .find_cname("cdn.example.com", None)
            .await
            .unwrap()
            .as_deref(),
        Some("d111.cloudfront.net")
    );
}

#[tokio::test]
async fn coexist_adds_only_missing_values_and_delete_only_values_spares_foreign() {
    let (client, state) = setup().await;
    seed_foreign(
        &state,
        "_acme-challenge.example.com",
        "TXT",
        "foreign-value",
        Value::Null,
    );
    let spec = DnsRecordSpec::new(
        "_acme-challenge.example.com",
        DnsRecordData::Txt(vec!["mine-1".into(), "foreign-value".into()]),
        owner("kxed-acme"),
    )
    .with_conflict(DnsConflictPolicy::Coexist);
    assert_eq!(
        client.upsert(&spec).await.unwrap(),
        DnsWriteOutcome::Created
    );
    assert_eq!(state.records.lock().unwrap().len(), 2);
    assert_eq!(
        client.upsert(&spec).await.unwrap(),
        DnsWriteOutcome::Unchanged
    );
    let key = DnsRecordKey::new("_acme-challenge.example.com", DnsRecordType::Txt)
        .only_values(vec!["mine-1".into(), "foreign-value".into()]);
    assert_eq!(
        client.delete(&key, &owner("kxed-acme")).await.unwrap(),
        DnsDeleteOutcome::Deleted
    );
    let records = state.records.lock().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["content"], "foreign-value");
}

#[tokio::test]
async fn rejects_unsupported_shapes_bad_credentials_and_redacts_debug() {
    let (client, _state) = setup().await;
    let alias = DnsRecordSpec::new(
        "www.example.com",
        DnsRecordData::Alias {
            record_type: DnsRecordType::A,
            alias: DnsAlias {
                target: "d111.cloudfront.net".into(),
                hosted_zone_id: "Z2FDTNDATAQYW2".into(),
                evaluate_target_health: false,
            },
        },
        owner("gw-websites:42"),
    );
    assert!(matches!(
        client.upsert(&alias).await,
        Err(DnsError::Unsupported(_))
    ));
    let txt_proxied = DnsRecordSpec::new(
        "x.example.com",
        DnsRecordData::Txt(vec!["v".into()]),
        owner("gw-websites:42"),
    )
    .with_proxied(true);
    assert!(matches!(
        client.upsert(&txt_proxied).await,
        Err(DnsError::Invalid(_))
    ));

    let state = Shared::default();
    let addr = serve(Router::new().route("/zones", get(zones)).with_state(state)).await;
    let wrong = DnsRecordClient::cloudflare(
        CloudflareConfig::new("wrong").with_api_base_url(format!("http://{addr}")),
    )
    .unwrap();
    let err = wrong
        .upsert(&a_spec("www.example.com", [1, 2, 3, 4], "o"))
        .await
        .unwrap_err();
    assert!(matches!(err, DnsError::Denied(_)), "{err}");
    let config = CloudflareConfig::new(TOKEN);
    assert!(!format!("{config:?} {wrong:?}").contains(TOKEN));
}
