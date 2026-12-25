use super::{Dns01Client, Dns01Config, DnsProvider, group_dns01_challenges};
use crate::server::RuntimeConfig;
use kxed_core::ConfigLoader;
use kxed_core::http::Router;
use kxed_core::http::extract::{Path, Query, State};
use kxed_core::http::get;
use kxed_core::http::{HeaderMap, StatusCode};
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

#[derive(Clone, Debug, PartialEq)]
struct Set {
    name: String,
    record_type: String,
    ttl: Option<u32>,
    values: Vec<String>,
    xml: String,
}

#[derive(Default)]
struct R53MockState {
    zones: Vec<(String, String)>,
    cnames: Mutex<HashMap<(String, String), String>>,
    sets: Mutex<Vec<Set>>,
    batches: Mutex<Vec<String>>,
    change_polls: Mutex<HashMap<String, usize>>,
    change_seq: Mutex<usize>,
}

fn checked(headers: &HeaderMap) -> bool {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/")
        && auth.contains("/us-east-1/route53/aws4_request")
        && auth.contains("Signature=")
        && headers.contains_key("x-amz-date")
        && headers.contains_key("x-amz-content-sha256")
}

fn deny() -> (StatusCode, String) {
    (
        StatusCode::FORBIDDEN,
        "<Error><Code>InvalidSignature</Code></Error>".into(),
    )
}

async fn r53_list_zones(
    State(state): State<Arc<R53MockState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> (StatusCode, String) {
    if !checked(&headers) {
        return deny();
    }
    let dnsname = q.get("dnsname").cloned().unwrap_or_default();
    let mut items = String::new();
    for (id, name) in &state.zones {
        if dnsname == *name || dnsname.ends_with(&format!(".{name}")) {
            items.push_str(&format!(
                "<HostedZone><Id>/hostedzone/{id}</Id><Name>{name}.</Name>\
                 <Config><PrivateZone>false</PrivateZone></Config></HostedZone>"
            ));
        }
    }
    (
        StatusCode::OK,
        format!(
            "<ListHostedZonesByNameResponse><HostedZones>{items}</HostedZones></ListHostedZonesByNameResponse>"
        ),
    )
}

async fn r53_list_rrsets(
    State(state): State<Arc<R53MockState>>,
    Path(zone_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> (StatusCode, String) {
    if !checked(&headers) {
        return deny();
    }
    let name = q
        .get("name")
        .map(|s| s.trim_end_matches('.').to_ascii_lowercase())
        .unwrap_or_default();
    let rtype = q.get("type").cloned().unwrap_or_default();
    let mut sets = String::new();
    if (rtype.is_empty() || rtype == "CNAME")
        && let Some(target) = state.cnames.lock().unwrap().get(&(zone_id, name.clone()))
    {
        sets.push_str(&format!(
                "<ResourceRecordSet><Name>{name}.</Name><Type>CNAME</Type><TTL>300</TTL>\
                 <ResourceRecords><ResourceRecord><Value>{target}.</Value></ResourceRecord></ResourceRecords>\
                 </ResourceRecordSet>"
            ));
    }
    if rtype.is_empty() || rtype == "TXT" {
        for set in state
            .sets
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.name == name && s.record_type == "TXT")
        {
            let records: String = set
                .values
                .iter()
                .map(|v| format!("<ResourceRecord><Value>{v}</Value></ResourceRecord>"))
                .collect();
            sets.push_str(&format!(
                "<ResourceRecordSet><Name>{name}.</Name><Type>TXT</Type><TTL>{}</TTL><ResourceRecords>{records}</ResourceRecords></ResourceRecordSet>",
                set.ttl.unwrap_or(60),
            ));
        }
    }
    (
        StatusCode::OK,
        format!(
            "<ListResourceRecordSetsResponse><ResourceRecordSets>{sets}</ResourceRecordSets></ListResourceRecordSetsResponse>"
        ),
    )
}

async fn r53_change_rrsets(
    State(state): State<Arc<R53MockState>>,
    Path(_zone_id): Path<String>,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, String) {
    if !checked(&headers) {
        return deny();
    }
    state.batches.lock().unwrap().push(body.clone());
    let mut sets = state.sets.lock().unwrap().clone();
    for change in extract_all_xml(&body, "Change") {
        let change = change.as_str();
        let action = extract_xml(change, "Action").unwrap_or_default();
        let name = extract_xml(change, "Name")
            .unwrap_or_default()
            .trim_end_matches('.')
            .to_ascii_lowercase();
        let record_type = extract_xml(change, "Type").unwrap_or_default();
        let ttls = extract_all_xml(change, "TTL");
        let values: Vec<String> = extract_all_xml(change, "Value");
        let pos = sets
            .iter()
            .position(|s| s.name == name && s.record_type == record_type);
        let fail = || {
            (
                StatusCode::BAD_REQUEST,
                "<Error><Code>InvalidChangeBatch</Code><Message>mismatch</Message></Error>"
                    .to_string(),
            )
        };
        let next = Set {
            name: name.clone(),
            record_type: record_type.clone(),
            ttl: ttls.first().and_then(|t| t.parse().ok()),
            values: values.clone(),
            xml: values.join(""),
        };
        match (action.as_str(), pos) {
            ("CREATE", Some(_)) => return fail(),
            ("CREATE", None) | ("UPSERT", None) => sets.push(next),
            ("UPSERT", Some(i)) => sets[i] = next,
            ("DELETE", Some(i)) if sets[i].values == values => {
                sets.remove(i);
            }
            _ => return fail(),
        }
    }
    *state.sets.lock().unwrap() = sets;
    let mut seq = state.change_seq.lock().unwrap();
    *seq += 1;
    let change_id = format!("CHG{}", *seq);
    (
        StatusCode::OK,
        format!(
            "<ChangeResourceRecordSetsResponse><ChangeInfo><Id>/change/{change_id}</Id><Status>PENDING</Status></ChangeInfo></ChangeResourceRecordSetsResponse>"
        ),
    )
}

async fn r53_get_change(
    State(state): State<Arc<R53MockState>>,
    Path(change_id): Path<String>,
    headers: HeaderMap,
) -> (StatusCode, String) {
    if !checked(&headers) {
        return deny();
    }
    let mut polls = state.change_polls.lock().unwrap();
    let count = polls.entry(change_id.clone()).or_insert(0);
    *count += 1;
    let status = if *count >= 2 { "INSYNC" } else { "PENDING" };
    (
        StatusCode::OK,
        format!(
            "<GetChangeResponse><ChangeInfo><Id>/change/{change_id}</Id><Status>{status}</Status></ChangeInfo></GetChangeResponse>"
        ),
    )
}

fn r53_router(state: Arc<R53MockState>) -> Router {
    Router::new()
        .route("/2013-04-01/hostedzonesbyname", get(r53_list_zones))
        .route(
            "/2013-04-01/hostedzone/{zone_id}/rrset",
            get(r53_list_rrsets).post(r53_change_rrsets),
        )
        .route("/2013-04-01/change/{change_id}", get(r53_get_change))
        .with_state(state)
}

async fn spawn_mock_r53(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        let _ = crate::protocol::http::serve_router(listener, app).await;
    });
    addr
}

fn r53_config(addr: SocketAddr, zone_id: Option<String>) -> Dns01Config {
    Dns01Config {
        provider: DnsProvider::Route53,
        api_token: None,
        zone_id,
        api_base_url: Some(format!("http://{addr}")),
        webhook_url: None,
        aws_access_key_id: Some("AKIDEXAMPLE".into()),
        aws_secret_access_key: Some("SECRET_TEST_KEY".into()),
        aws_session_token: Some("TOKEN_TEST".into()),
        aws_region: Some("us-east-1".into()),
        change_poll_interval: Some(Duration::ZERO),
        propagation_wait: Duration::ZERO,
    }
}

fn txt_set(state: &R53MockState, name: &str) -> Option<Vec<String>> {
    state
        .sets
        .lock()
        .unwrap()
        .iter()
        .find(|s| s.name == name && s.record_type == "TXT")
        .map(|s| s.values.clone())
}

#[tokio::test]
async fn route53_aggregates_apex_and_wildcard_txt_polls_insync_and_cleans_precisely() {
    let state = Arc::new(R53MockState {
        zones: vec![("Z_MAIN".into(), "example.com".into())],
        ..Default::default()
    });
    state.sets.lock().unwrap().push(Set {
        name: "_acme-challenge.example.com".into(),
        record_type: "TXT".into(),
        ttl: Some(60),
        values: vec!["\"existing-unrelated\"".into()],
        xml: String::new(),
    });
    let addr = spawn_mock_r53(r53_router(state.clone())).await;
    let config = r53_config(addr, None);
    let debug = format!("{config:?}");
    assert!(!debug.contains("SECRET_TEST_KEY"), "{debug}");
    assert!(!debug.contains("AKIDEXAMPLE"), "{debug}");

    let client = Dns01Client::new(config).expect("r53 client");
    let groups = group_dns01_challenges(&[
        ("example.com".into(), "val-apex".into()),
        ("*.example.com".into(), "val-wild".into()),
    ]);
    let record = client.present_group(&groups[0]).await.expect("present");
    let after = txt_set(&state, "_acme-challenge.example.com").unwrap();
    assert!(after[0].contains("existing-unrelated"));
    assert!(after.iter().any(|v| v.contains("val-apex")));
    assert!(after.iter().any(|v| v.contains("val-wild")));
    assert_eq!(*state.change_polls.lock().unwrap().get("CHG1").unwrap(), 2);

    client.cleanup(&record).await.expect("cleanup");
    let remaining = txt_set(&state, "_acme-challenge.example.com").unwrap();
    assert!(remaining.iter().any(|v| v.contains("existing-unrelated")));
    assert!(
        !remaining
            .iter()
            .any(|v| v.contains("val-apex") || v.contains("val-wild"))
    );
    assert!(txt_set(&state, "_owner-txt._acme-challenge.example.com").is_none());
}

#[tokio::test]
async fn route53_follows_cname_delegation_across_zones_and_rejects_loops() {
    let state = Arc::new(R53MockState {
        zones: vec![
            ("Z_MAIN".into(), "example.com".into()),
            ("Z_DELEG".into(), "acme-zone.net".into()),
        ],
        ..Default::default()
    });
    state.cnames.lock().unwrap().insert(
        ("Z_MAIN".into(), "_acme-challenge.app.example.com".into()),
        "_acme-challenge.app.acme-zone.net".into(),
    );
    let addr = spawn_mock_r53(r53_router(state.clone())).await;
    let client = Dns01Client::new(r53_config(addr, None)).expect("r53 client");

    let record = client
        .present("app.example.com", "delegated-val")
        .await
        .expect("delegated present");
    let written = txt_set(&state, "_acme-challenge.app.acme-zone.net").unwrap();
    assert!(written.iter().any(|v| v.contains("delegated-val")));
    client.cleanup(&record).await.expect("delegated cleanup");
    assert!(txt_set(&state, "_acme-challenge.app.acme-zone.net").is_none());

    state.cnames.lock().unwrap().insert(
        ("Z_MAIN".into(), "_acme-challenge.loop.example.com".into()),
        "_acme-challenge.loop.example.com".into(),
    );
    let err = client
        .present("loop.example.com", "v")
        .await
        .expect_err("loop must fail");
    assert!(err.contains("loop"), "{err}");
}

#[test]
fn route53_config_validation_and_redaction() {
    let ok = load_server_toml(
        "[tls]\nenabled = true\n[tls.acme]\nenabled = true\nchallenge = \"dns-01\"\ndomains = [\"example.com\", \"*.example.com\"]\n[tls.acme.dns]\nprovider = \"route53\"\naws_access_key_id = \"AKIA_CFG\"\naws_secret_access_key = \"SECRET_CFG\"\npropagation_wait = \"0s\"\n",
    )
    .expect("route53 config must pass with tls-acme-route53");
    let dns = ok
        .into_parts()
        .server
        .serve
        .tls
        .unwrap()
        .acme
        .unwrap()
        .dns
        .unwrap();
    assert!(dns.provider.is_route53());
    let debug = format!("{dns:?}");
    assert!(!debug.contains("AKIA_CFG") && !debug.contains("SECRET_CFG"));

    let half = load_server_toml(
        "[tls]\nenabled = true\n[tls.acme]\nenabled = true\nchallenge = \"dns-01\"\ndomains = [\"example.com\"]\n[tls.acme.dns]\nprovider = \"route53\"\naws_access_key_id = \"ONLY_KEY\"\n",
    )
    .err()
    .expect("half creds must fail");
    assert!(half.contains("aws_secret_access_key"), "{half}");
}

fn extract_xml(xml: &str, tag: &str) -> Option<String> {
    extract_all_xml(xml, tag).into_iter().next()
}

fn extract_all_xml(xml: &str, tag: &str) -> Vec<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(s) = rest.find(&open) {
        let after = &rest[s + open.len()..];
        let Some(e) = after.find(&close) else {
            break;
        };
        out.push(after[..e].to_owned());
        rest = &after[e + close.len()..];
    }
    out
}
