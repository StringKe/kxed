use super::support::{owner, serve};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use kxed_plugins::dns::{
    Acs3Request, AliDnsConfig, DnsDeleteOutcome, DnsError, DnsRecordClient, DnsRecordData,
    DnsRecordKey, DnsRecordSpec, DnsRecordType, DnsWriteOutcome, acs3_sign,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};

const KEY_ID: &str = "LTAI_TEST";
const KEY_SECRET: &str = "alidns-secret";

#[derive(Default)]
struct Mock {
    records: Mutex<Vec<HashMap<String, String>>>,
    calls: Mutex<Vec<String>>,
    seq: Mutex<u32>,
    fail_remark: Mutex<bool>,
}

type Shared = Arc<Mock>;

fn error(status: StatusCode, code: &str) -> (StatusCode, Json<Value>) {
    (
        status,
        Json(json!({"Code": code, "Message": "mock", "RequestId": "R"})),
    )
}

fn signature_ok(headers: &HeaderMap, query: &HashMap<String, String>) -> bool {
    let get = |n: &str| {
        headers
            .get(n)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    };
    let pairs: Vec<(&str, &str)> = query
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let host = get("host");
    let (action, version, date, nonce, sha) = (
        get("x-acs-action"),
        get("x-acs-version"),
        get("x-acs-date"),
        get("x-acs-signature-nonce"),
        get("x-acs-content-sha256"),
    );
    let expected = acs3_sign(
        &Acs3Request {
            method: "POST",
            host: &host,
            action: &action,
            version: &version,
            query: &pairs,
            date: &date,
            nonce: &nonce,
            content_sha256: &sha,
            security_token: None,
        },
        KEY_ID,
        KEY_SECRET,
    );
    version == "2015-01-09" && get("authorization") == expected.authorization
}

fn record_json(r: &HashMap<String, String>) -> Value {
    json!({
        "RecordId": r["id"], "RR": r["rr"], "Type": r["type"], "Value": r["value"],
        "TTL": r["ttl"].parse::<u32>().unwrap(), "Remark": r.get("remark"), "DomainName": "example.com"
    })
}

async fn rpc(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    if !signature_ok(&headers, &q) {
        return error(StatusCode::BAD_REQUEST, "SignatureDoesNotMatch");
    }
    let action = headers["x-acs-action"].to_str().unwrap().to_owned();
    s.calls.lock().unwrap().push(action.clone());
    let mut records = s.records.lock().unwrap();
    match action.as_str() {
        "DescribeDomainInfo" if q["DomainName"] == "example.com" => {
            (StatusCode::OK, Json(json!({"DomainName": "example.com"})))
        }
        "DescribeDomainInfo" => error(StatusCode::BAD_REQUEST, "InvalidDomainName.NoExist"),
        "DescribeSubDomainRecords" => {
            let zone = &q["DomainName"];
            let sub = &q["SubDomain"];
            let list: Vec<Value> = records
                .iter()
                .filter(|r| {
                    let full = if r["rr"] == "@" {
                        zone.clone()
                    } else {
                        format!("{}.{zone}", r["rr"])
                    };
                    &full == sub
                })
                .map(record_json)
                .collect();
            (
                StatusCode::OK,
                Json(json!({"TotalCount": list.len(), "DomainRecords": {"Record": list}})),
            )
        }
        "AddDomainRecord" => {
            let mut seq = s.seq.lock().unwrap();
            *seq += 1;
            let id = format!("{}", 1000 + *seq);
            records.push(HashMap::from([
                ("id".to_owned(), id.clone()),
                ("rr".to_owned(), q["RR"].clone()),
                ("type".to_owned(), q["Type"].clone()),
                ("value".to_owned(), q["Value"].clone()),
                ("ttl".to_owned(), q["TTL"].clone()),
            ]));
            (StatusCode::OK, Json(json!({"RecordId": id})))
        }
        "UpdateDomainRecordRemark" if *s.fail_remark.lock().unwrap() => {
            error(StatusCode::FORBIDDEN, "Forbidden.RAM")
        }
        "UpdateDomainRecordRemark" => {
            let target = records
                .iter_mut()
                .find(|r| r["id"] == q["RecordId"])
                .unwrap();
            target.insert("remark".into(), q["Remark"].clone());
            (StatusCode::OK, Json(json!({})))
        }
        "UpdateDomainRecord" => {
            let target = records
                .iter_mut()
                .find(|r| r["id"] == q["RecordId"])
                .unwrap();
            for (field, key) in [
                ("value", "Value"),
                ("ttl", "TTL"),
                ("type", "Type"),
                ("rr", "RR"),
            ] {
                target.insert(field.into(), q[key].clone());
            }
            (StatusCode::OK, Json(json!({})))
        }
        "DeleteDomainRecord" => {
            records.retain(|r| r["id"] != q["RecordId"]);
            (StatusCode::OK, Json(json!({})))
        }
        _ => error(StatusCode::BAD_REQUEST, "InvalidAction.NotFound"),
    }
}

async fn setup(domain: Option<&str>) -> (DnsRecordClient, Shared) {
    let state = Shared::default();
    let addr = serve(
        Router::new()
            .route("/", post(rpc))
            .with_state(state.clone()),
    )
    .await;
    let mut config = AliDnsConfig::new(KEY_ID, KEY_SECRET).with_endpoint(format!("http://{addr}"));
    if let Some(domain) = domain {
        config = config.with_domain(domain);
    }
    (DnsRecordClient::alidns(config).unwrap(), state)
}

fn spec(name: &str, ip: [u8; 4], marker: &str) -> DnsRecordSpec {
    DnsRecordSpec::new(
        name,
        DnsRecordData::A(vec![Ipv4Addr::from(ip)]),
        owner(marker),
    )
}

#[test]
fn acs3_matches_official_rpc_example() {
    let sha = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let signed = acs3_sign(
        &Acs3Request {
            method: "POST",
            host: "ecs.cn-shanghai.aliyuncs.com",
            action: "RunInstances",
            version: "2014-05-26",
            query: &[
                ("RegionId", "cn-shanghai"),
                (
                    "ImageId",
                    "win2019_1809_x64_dtc_zh-cn_40G_alibase_20230811.vhd",
                ),
            ],
            date: "2023-10-26T10:22:32Z",
            nonce: "3156853299f313e23d1673dc12e1703d",
            content_sha256: sha,
            security_token: None,
        },
        "YourAccessKeyId",
        "YourAccessKeySecret",
    );
    assert_eq!(
        signed.signature,
        "06563a9e1b43f5dfe96b81484da74bceab24a1d853912eee15083a6f0f3283c0"
    );
    assert_eq!(
        signed.authorization,
        "ACS3-HMAC-SHA256 Credential=YourAccessKeyId,SignedHeaders=host;x-acs-action;x-acs-content-sha256;x-acs-date;x-acs-signature-nonce;x-acs-version,Signature=06563a9e1b43f5dfe96b81484da74bceab24a1d853912eee15083a6f0f3283c0"
    );
}

#[tokio::test]
async fn creates_with_remark_marker_is_idempotent_and_updates_in_place() {
    let (client, state) = setup(Some("example.com")).await;
    let s = spec("www.example.com", [203, 0, 113, 7], "gw-websites:42");
    assert_eq!(client.upsert(&s).await.unwrap(), DnsWriteOutcome::Created);
    {
        let records = state.records.lock().unwrap();
        assert_eq!(records[0]["rr"], "www");
        assert_eq!(records[0]["remark"], "gw-websites:42");
        assert_eq!(records[0]["ttl"], "600");
    }
    assert_eq!(client.upsert(&s).await.unwrap(), DnsWriteOutcome::Unchanged);
    let moved = spec("www.example.com", [203, 0, 113, 9], "gw-websites:42");
    assert_eq!(
        client.upsert(&moved).await.unwrap(),
        DnsWriteOutcome::Updated
    );
    assert!(
        state
            .calls
            .lock()
            .unwrap()
            .contains(&"UpdateDomainRecord".to_owned())
    );
    assert_eq!(state.records.lock().unwrap()[0]["value"], "203.0.113.9");
    let apex = spec("example.com", [203, 0, 113, 1], "gw-websites:42");
    client.upsert(&apex).await.unwrap();
    assert_eq!(state.records.lock().unwrap()[1]["rr"], "@");
}

#[tokio::test]
async fn foreign_records_conflict_and_delete_is_owner_scoped() {
    let (client, state) = setup(Some("example.com")).await;
    state.records.lock().unwrap().push(HashMap::from([
        ("id".to_owned(), "1".to_owned()),
        ("rr".to_owned(), "www".to_owned()),
        ("type".to_owned(), "A".to_owned()),
        ("value".to_owned(), "198.51.100.1".to_owned()),
        ("ttl".to_owned(), "600".to_owned()),
    ]));
    assert!(matches!(
        client
            .upsert(&spec("www.example.com", [203, 0, 113, 7], "gw-websites:42"))
            .await,
        Err(DnsError::Conflict(_))
    ));
    let key = DnsRecordKey::new("www.example.com", DnsRecordType::A);
    assert!(matches!(
        client.delete(&key, &owner("gw-websites:42")).await,
        Err(DnsError::Conflict(_))
    ));
    assert_eq!(state.records.lock().unwrap().len(), 1);
    client
        .upsert(&spec("api.example.com", [203, 0, 113, 7], "gw-websites:42"))
        .await
        .unwrap();
    let key = DnsRecordKey::new("api.example.com", DnsRecordType::A);
    assert_eq!(
        client.delete(&key, &owner("gw-websites:42")).await.unwrap(),
        DnsDeleteOutcome::Deleted
    );
    assert_eq!(
        client.delete(&key, &owner("gw-websites:42")).await.unwrap(),
        DnsDeleteOutcome::Absent
    );
}

#[tokio::test]
async fn discovers_domain_and_rolls_back_when_remark_cannot_be_written() {
    let (client, state) = setup(None).await;
    client
        .upsert(&spec("a.b.example.com", [203, 0, 113, 7], "gw-websites:42"))
        .await
        .unwrap();
    assert_eq!(state.records.lock().unwrap()[0]["rr"], "a.b");
    assert_eq!(
        state
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| *c == "DescribeDomainInfo")
            .count(),
        3
    );
    *state.fail_remark.lock().unwrap() = true;
    let err = client
        .upsert(&spec("c.example.com", [203, 0, 113, 8], "gw-websites:42"))
        .await
        .unwrap_err();
    assert!(matches!(err, DnsError::Denied(_)), "{err}");
    assert_eq!(state.records.lock().unwrap().len(), 1);
    assert!(matches!(
        client
            .upsert(&spec("www.example.org", [1, 2, 3, 4], "o"))
            .await,
        Err(DnsError::NotFound(_))
    ));
}

#[tokio::test]
async fn wrong_secret_is_denied_and_debug_is_redacted() {
    let state = Shared::default();
    let addr = serve(Router::new().route("/", post(rpc)).with_state(state)).await;
    let config = AliDnsConfig::new(KEY_ID, "wrong-secret")
        .with_domain("example.com")
        .with_endpoint(format!("http://{addr}"));
    assert!(!format!("{config:?}").contains("wrong-secret"));
    let client = DnsRecordClient::alidns(config).unwrap();
    let err = client
        .upsert(&spec("www.example.com", [1, 2, 3, 4], "o"))
        .await
        .unwrap_err();
    assert!(matches!(err, DnsError::Denied(_)), "{err}");
    assert_eq!(err.code(), "dns_denied");
}
