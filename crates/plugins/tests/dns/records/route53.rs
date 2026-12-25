use super::support::{owner, serve};
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use kxed_plugins::aws_sigv4::AwsCredentials;
use kxed_plugins::dns::{
    DnsAlias, DnsConflictPolicy, DnsDeleteOutcome, DnsError, DnsRecordClient, DnsRecordData,
    DnsRecordKey, DnsRecordSpec, DnsRecordType, DnsTtl, DnsWriteOutcome, Route53Config,
};
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
struct Set {
    name: String,
    record_type: String,
    xml: String,
}

#[derive(Default)]
struct Mock {
    sets: Mutex<Vec<Set>>,
    batches: Mutex<Vec<String>>,
    polls: Mutex<HashMap<String, usize>>,
    auth: Mutex<Vec<String>>,
}

type Shared = Arc<Mock>;

fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&format!("</{name}>"))? + start;
    Some(&xml[start..end])
}

fn blocks<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(s) = rest.find(&open) {
        let after = &rest[s + open.len()..];
        let Some(e) = after.find(&close) else { break };
        out.push(&after[..e]);
        rest = &after[e + close.len()..];
    }
    out
}

fn wire_name(name: &str) -> String {
    name.replace('*', "\\052")
}

fn checked(headers: &HeaderMap, s: &Mock) -> bool {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    s.auth.lock().unwrap().push(auth.to_owned());
    auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIA_TEST/")
        && auth.contains("/us-east-1/route53/aws4_request")
}

async fn zones(State(s): State<Shared>, headers: HeaderMap) -> (StatusCode, String) {
    if !checked(&headers, &s) {
        return (
            StatusCode::FORBIDDEN,
            "<Error><Code>InvalidSignature</Code></Error>".into(),
        );
    }
    (
        StatusCode::OK,
        "<R><HostedZones><HostedZone><Id>/hostedzone/Z_MAIN</Id><Name>example.com.</Name><Config><PrivateZone>false</PrivateZone></Config></HostedZone></HostedZones></R>".into(),
    )
}

async fn list(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> (StatusCode, String) {
    if !checked(&headers, &s) {
        return (
            StatusCode::FORBIDDEN,
            "<Error><Code>InvalidSignature</Code></Error>".into(),
        );
    }
    let name = q
        .get("name")
        .cloned()
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_owned();
    let wanted_type = q.get("type").cloned();
    let body: String = s
        .sets
        .lock()
        .unwrap()
        .iter()
        .filter(|set| {
            set.name == name && wanted_type.as_ref().is_none_or(|t| *t == set.record_type)
        })
        .map(|set| {
            set.xml.replace(
                &format!("<Name>{}.</Name>", set.name),
                &format!("<Name>{}.</Name>", wire_name(&set.name)),
            )
        })
        .collect();
    (
        StatusCode::OK,
        format!("<R><ResourceRecordSets>{body}</ResourceRecordSets></R>"),
    )
}

async fn change(
    State(s): State<Shared>,
    Path(_zone): Path<String>,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, String) {
    if !checked(&headers, &s) {
        return (
            StatusCode::FORBIDDEN,
            "<Error><Code>InvalidSignature</Code></Error>".into(),
        );
    }
    s.batches.lock().unwrap().push(body.clone());
    let mut sets = s.sets.lock().unwrap().clone();
    for change in blocks(&body, "Change") {
        let action = tag(change, "Action").unwrap();
        let xml = format!(
            "<ResourceRecordSet>{}</ResourceRecordSet>",
            tag(change, "ResourceRecordSet").unwrap()
        );
        let name = tag(&xml, "Name")
            .unwrap()
            .trim_end_matches('.')
            .replace("\\052", "*");
        let record_type = tag(&xml, "Type").unwrap().to_owned();
        let pos = sets
            .iter()
            .position(|x| x.name == name && x.record_type == record_type);
        let fail = |m: &str| {
            (
                StatusCode::BAD_REQUEST,
                format!("<Error><Code>InvalidChangeBatch</Code><Message>{m}</Message></Error>"),
            )
        };
        match (action, pos) {
            ("CREATE", Some(_)) => {
                return fail("Tried to create resource record set but it already exists");
            }
            ("CREATE", None) => sets.push(Set {
                name,
                record_type,
                xml,
            }),
            ("UPSERT", Some(i)) => {
                sets[i] = Set {
                    name,
                    record_type,
                    xml,
                }
            }
            ("UPSERT", None) => sets.push(Set {
                name,
                record_type,
                xml,
            }),
            ("DELETE", Some(i)) if sets[i].xml == xml => {
                sets.remove(i);
            }
            _ => {
                return fail(
                    "Tried to delete resource record set but it was not found or values differ",
                );
            }
        }
    }
    *s.sets.lock().unwrap() = sets;
    let id = format!("CHG{}", s.batches.lock().unwrap().len());
    (
        StatusCode::OK,
        format!("<R><ChangeInfo><Id>/change/{id}</Id><Status>PENDING</Status></ChangeInfo></R>"),
    )
}

async fn get_change(State(s): State<Shared>, Path(id): Path<String>) -> (StatusCode, String) {
    let mut polls = s.polls.lock().unwrap();
    let count = polls.entry(id.clone()).or_insert(0);
    *count += 1;
    let status = if *count >= 2 { "INSYNC" } else { "PENDING" };
    (
        StatusCode::OK,
        format!("<R><ChangeInfo><Id>/change/{id}</Id><Status>{status}</Status></ChangeInfo></R>"),
    )
}

async fn setup() -> (DnsRecordClient, Shared) {
    let state = Shared::default();
    let app = Router::new()
        .route("/2013-04-01/hostedzonesbyname", get(zones))
        .route(
            "/2013-04-01/hostedzone/{zone}/rrset",
            get(list).post(change),
        )
        .route("/2013-04-01/change/{id}", get(get_change))
        .with_state(state.clone());
    let addr = serve(app).await;
    let credentials =
        AwsCredentials::new("AKIA_TEST", "SECRET_TEST_KEY").with_session_token("TOKEN_TEST");
    let config = Route53Config::new(credentials)
        .with_api_base_url(format!("http://{addr}"))
        .with_change_poll_interval(Duration::ZERO);
    (DnsRecordClient::route53(config).unwrap(), state)
}

fn a_spec(name: &str, ips: &[[u8; 4]], marker: &str) -> DnsRecordSpec {
    DnsRecordSpec::new(
        name,
        DnsRecordData::A(ips.iter().map(|i| Ipv4Addr::from(*i)).collect()),
        owner(marker),
    )
}

fn seed(state: &Shared, name: &str, record_type: &str, values: &[&str]) {
    let records: String = values
        .iter()
        .map(|v| format!("<ResourceRecord><Value>{v}</Value></ResourceRecord>"))
        .collect();
    state.sets.lock().unwrap().push(Set {
        name: name.into(),
        record_type: record_type.into(),
        xml: format!("<ResourceRecordSet><Name>{name}.</Name><Type>{record_type}</Type><TTL>300</TTL><ResourceRecords>{records}</ResourceRecords></ResourceRecordSet>"),
    });
}

#[tokio::test]
async fn creates_record_and_owner_marker_in_one_atomic_batch_and_waits_for_insync() {
    let (client, state) = setup().await;
    let spec = a_spec(
        "www.example.com",
        &[[203, 0, 113, 7], [203, 0, 113, 8]],
        "gw-websites:42",
    );
    assert_eq!(
        client.upsert(&spec).await.unwrap(),
        DnsWriteOutcome::Created
    );
    let batches = state.batches.lock().unwrap().clone();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].matches("<Change>").count(), 2);
    assert!(batches[0].contains("<Name>_owner-a.www.example.com.</Name>"));
    assert!(batches[0].contains("&quot;gw-websites:42&quot;"));
    assert_eq!(*state.polls.lock().unwrap().get("CHG1").unwrap(), 2);
    assert!(
        state
            .auth
            .lock()
            .unwrap()
            .iter()
            .all(|a| a.contains("Signature="))
    );

    assert_eq!(
        client.upsert(&spec).await.unwrap(),
        DnsWriteOutcome::Unchanged
    );
    assert_eq!(state.batches.lock().unwrap().len(), 1);
    let ttl = spec.clone().with_ttl(DnsTtl::Seconds(60));
    assert_eq!(client.upsert(&ttl).await.unwrap(), DnsWriteOutcome::Updated);
    assert_eq!(state.batches.lock().unwrap().len(), 2);
    assert!(state.batches.lock().unwrap()[1].contains("<Action>UPSERT</Action>"));
    assert!(
        state
            .sets
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.record_type == "A" && s.xml.contains("<TTL>60</TTL>"))
    );
}

#[tokio::test]
async fn unowned_or_foreign_marked_record_sets_return_conflict_without_changes() {
    let (client, state) = setup().await;
    seed(&state, "www.example.com", "A", &["198.51.100.1"]);
    let spec = a_spec("www.example.com", &[[203, 0, 113, 7]], "gw-websites:42");
    assert!(matches!(
        client.upsert(&spec).await,
        Err(DnsError::Conflict(_))
    ));
    let key = DnsRecordKey::new("www.example.com", DnsRecordType::A);
    assert!(matches!(
        client.delete(&key, &owner("gw-websites:42")).await,
        Err(DnsError::Conflict(_))
    ));
    seed(
        &state,
        "_owner-a.api.example.com",
        "TXT",
        &["&quot;other-owner&quot;"],
    );
    seed(&state, "api.example.com", "A", &["198.51.100.2"]);
    let err = client
        .upsert(&a_spec(
            "api.example.com",
            &[[203, 0, 113, 7]],
            "gw-websites:42",
        ))
        .await
        .unwrap_err();
    assert!(matches!(err, DnsError::Conflict(_)), "{err}");
    assert!(state.batches.lock().unwrap().is_empty());
    seed(&state, "app.example.com", "CNAME", &["x.example.net"]);
    assert!(matches!(
        client
            .upsert(&a_spec(
                "app.example.com",
                &[[203, 0, 113, 7]],
                "gw-websites:42"
            ))
            .await,
        Err(DnsError::Conflict(_))
    ));
}

#[tokio::test]
async fn alias_record_carries_hosted_zone_and_target_health_and_deletes_with_marker() {
    let (client, state) = setup().await;
    let spec = DnsRecordSpec::new(
        "cdn.example.com",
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
    assert_eq!(
        client.upsert(&spec).await.unwrap(),
        DnsWriteOutcome::Created
    );
    let batch = state.batches.lock().unwrap()[0].clone();
    assert!(batch.contains("<AliasTarget><HostedZoneId>Z2FDTNDATAQYW2</HostedZoneId><DNSName>d111.cloudfront.net.</DNSName><EvaluateTargetHealth>false</EvaluateTargetHealth></AliasTarget>"), "{batch}");
    assert!(!batch.contains("<TTL>300</TTL><ResourceRecords></ResourceRecords>"));
    assert_eq!(
        client.upsert(&spec).await.unwrap(),
        DnsWriteOutcome::Unchanged
    );
    let key = DnsRecordKey::new("cdn.example.com", DnsRecordType::A);
    assert_eq!(
        client.delete(&key, &owner("gw-websites:42")).await.unwrap(),
        DnsDeleteOutcome::Deleted
    );
    assert!(state.sets.lock().unwrap().is_empty());
    assert_eq!(
        client.delete(&key, &owner("gw-websites:42")).await.unwrap(),
        DnsDeleteOutcome::Absent
    );
}

#[tokio::test]
async fn wildcard_names_round_trip_through_octal_escapes() {
    let (client, state) = setup().await;
    let spec = a_spec("*.example.com", &[[203, 0, 113, 7]], "gw-websites:42");
    assert_eq!(
        client.upsert(&spec).await.unwrap(),
        DnsWriteOutcome::Created
    );
    assert_eq!(
        client.upsert(&spec).await.unwrap(),
        DnsWriteOutcome::Unchanged
    );
    assert_eq!(state.batches.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn coexist_merges_with_foreign_values_and_only_values_delete_spares_them() {
    let (client, state) = setup().await;
    seed(
        &state,
        "_acme-challenge.example.com",
        "TXT",
        &["&quot;existing&quot;"],
    );
    let spec = DnsRecordSpec::new(
        "_acme-challenge.example.com",
        DnsRecordData::Txt(vec!["v1".into(), "v2".into()]),
        owner("kxed-acme"),
    )
    .with_ttl(DnsTtl::Seconds(60))
    .with_conflict(DnsConflictPolicy::Coexist);
    assert_eq!(
        client.upsert(&spec).await.unwrap(),
        DnsWriteOutcome::Updated
    );
    let merged = state.sets.lock().unwrap()[0].xml.clone();
    assert!(merged.find("existing").unwrap() < merged.find("v1").unwrap() && merged.contains("v2"));
    assert_eq!(
        client.upsert(&spec).await.unwrap(),
        DnsWriteOutcome::Unchanged
    );
    let key = DnsRecordKey::new("_acme-challenge.example.com", DnsRecordType::Txt)
        .only_values(vec!["v1".into(), "v2".into()]);
    assert_eq!(
        client.delete(&key, &owner("kxed-acme")).await.unwrap(),
        DnsDeleteOutcome::Deleted
    );
    let left = state.sets.lock().unwrap()[0].xml.clone();
    assert!(left.contains("existing") && !left.contains("v1"));
}

#[tokio::test]
async fn cname_lookup_credentials_redaction_and_zone_errors() {
    let (client, state) = setup().await;
    seed(
        &state,
        "_acme-challenge.app.example.com",
        "CNAME",
        &["_acme-challenge.app.acme-zone.net."],
    );
    assert_eq!(
        client
            .find_cname("_acme-challenge.app.example.com", None)
            .await
            .unwrap()
            .as_deref(),
        Some("_acme-challenge.app.acme-zone.net")
    );
    assert!(
        client
            .find_cname("none.example.com", None)
            .await
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        client
            .upsert(&a_spec("www.example.org", &[[1, 2, 3, 4]], "o"))
            .await,
        Err(DnsError::NotFound(_))
    ));
    let config = Route53Config::new(
        AwsCredentials::new("AKIA_TEST", "SECRET_TEST_KEY").with_session_token("TOKEN_TEST"),
    );
    let debug = format!("{config:?} {client:?}");
    assert!(
        !debug.contains("SECRET_TEST_KEY")
            && !debug.contains("TOKEN_TEST")
            && !debug.contains("AKIA_TEST"),
        "{debug}"
    );
    assert!(matches!(
        client
            .upsert(&a_spec("www.example.com", &[[1, 2, 3, 4]], "o").with_proxied(true))
            .await,
        Err(DnsError::Unsupported(_))
    ));
}
