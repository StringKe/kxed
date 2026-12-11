use super::sigv4::{sign_request, AwsCredentials, SigV4Request};
use super::{group_dns01_challenges, Dns01Client, Dns01Config, DnsProvider};
use crate::server::RuntimeConfig;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::ConfigLoader;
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

async fn spawn_mock_r53(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

#[derive(Default)]
struct R53MockState {
    zones: Vec<(String, String)>,
    cnames: Mutex<HashMap<(String, String), String>>,
    txts: Mutex<HashMap<(String, String), Vec<String>>>,
    change_batches: Mutex<Vec<(String, String)>>,
    change_polls: Mutex<HashMap<String, usize>>,
    change_seq: Mutex<usize>,
    auth_headers: Mutex<Vec<Option<String>>>,
}

fn check_sigv4(headers: &HeaderMap, state: &R53MockState) -> bool {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let ok = auth.as_deref().is_some_and(|a| {
        a.starts_with("AWS4-HMAC-SHA256 Credential=AKIA_TEST/")
            && a.contains("/us-east-1/route53/aws4_request")
            && a.contains("Signature=")
    }) && headers.contains_key("x-amz-date")
        && headers.contains_key("x-amz-content-sha256");
    state.auth_headers.lock().unwrap().push(auth);
    ok
}

async fn r53_list_zones(
    State(state): State<Arc<R53MockState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> (StatusCode, String) {
    if !check_sigv4(&headers, &state) {
        return (
            StatusCode::FORBIDDEN,
            "<Error><Code>InvalidSignature</Code></Error>".into(),
        );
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
        format!("<ListHostedZonesByNameResponse><HostedZones>{items}</HostedZones></ListHostedZonesByNameResponse>"),
    )
}

async fn r53_list_rrsets(
    State(state): State<Arc<R53MockState>>,
    Path(zone_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> (StatusCode, String) {
    if !check_sigv4(&headers, &state) {
        return (
            StatusCode::FORBIDDEN,
            "<Error><Code>InvalidSignature</Code></Error>".into(),
        );
    }
    let name = q
        .get("name")
        .map(|s| s.trim_end_matches('.').to_ascii_lowercase())
        .unwrap_or_default();
    let rtype = q.get("type").cloned().unwrap_or_default();
    let mut sets = String::new();
    if rtype == "CNAME" {
        if let Some(target) = state.cnames.lock().unwrap().get(&(zone_id, name.clone())) {
            sets.push_str(&format!(
                "<ResourceRecordSet><Name>{name}.</Name><Type>CNAME</Type><TTL>300</TTL>\
                 <ResourceRecords><ResourceRecord><Value>{target}.</Value></ResourceRecord></ResourceRecords>\
                 </ResourceRecordSet>"
            ));
        }
    } else if rtype == "TXT" {
        if let Some(vals) = state.txts.lock().unwrap().get(&(zone_id, name.clone())) {
            let rr: String = vals
                .iter()
                .map(|v| format!("<ResourceRecord><Value>&quot;{v}&quot;</Value></ResourceRecord>"))
                .collect();
            sets.push_str(&format!(
                "<ResourceRecordSet><Name>{name}.</Name><Type>TXT</Type><TTL>60</TTL>\
                 <ResourceRecords>{rr}</ResourceRecords></ResourceRecordSet>"
            ));
        }
    }
    (
        StatusCode::OK,
        format!("<ListResourceRecordSetsResponse><ResourceRecordSets>{sets}</ResourceRecordSets></ListResourceRecordSetsResponse>"),
    )
}

async fn r53_change_rrsets(
    State(state): State<Arc<R53MockState>>,
    Path(zone_id): Path<String>,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, String) {
    if !check_sigv4(&headers, &state) {
        return (
            StatusCode::FORBIDDEN,
            "<Error><Code>InvalidSignature</Code></Error>".into(),
        );
    }
    state
        .change_batches
        .lock()
        .unwrap()
        .push((zone_id.clone(), body.clone()));
    let action = extract_xml(&body, "Action").unwrap_or_default();
    let name = extract_xml(&body, "Name")
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let vals = extract_all_xml(&body, "Value")
        .into_iter()
        .map(|v| v.replace("&quot;", "\"").trim_matches('"').to_owned())
        .collect::<Vec<_>>();
    let mut txts = state.txts.lock().unwrap();
    if action == "DELETE" {
        txts.remove(&(zone_id, name));
    } else {
        txts.insert((zone_id, name), vals);
    }
    drop(txts);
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
    if !check_sigv4(&headers, &state) {
        return (
            StatusCode::FORBIDDEN,
            "<Error><Code>InvalidSignature</Code></Error>".into(),
        );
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

fn r53_config(addr: SocketAddr, zone_id: Option<String>) -> Dns01Config {
    Dns01Config {
        provider: DnsProvider::Route53,
        api_token: None,
        zone_id,
        api_base_url: Some(format!("http://{addr}")),
        webhook_url: None,
        aws_access_key_id: Some("AKIA_TEST".into()),
        aws_secret_access_key: Some("SECRET_TEST_KEY".into()),
        aws_session_token: Some("TOKEN_TEST".into()),
        aws_region: Some("us-east-1".into()),
        change_poll_interval: Some(Duration::ZERO),
        propagation_wait: Duration::ZERO,
    }
}

#[test]
fn sigv4_produces_deterministic_authorization_and_session_header() {
    let creds = AwsCredentials {
        access_key_id: "AKIDEXAMPLE".into(),
        secret_access_key: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into(),
        session_token: Some("FwoGZXIvYXdz".into()),
    };
    let signed = sign_request(
        &SigV4Request {
            method: "GET",
            host: "route53.amazonaws.com",
            path: "/2013-04-01/hostedzonesbyname",
            query: &[("maxitems", "100"), ("dnsname", "example.com")],
            body: b"",
            region: "us-east-1",
            service: "route53",
        },
        &creds,
        1_440_938_160,
    );
    assert_eq!(signed.amz_date, "20150830T123600Z");
    assert_eq!(
        signed.payload_sha256,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert!(signed
        .authorization
        .starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/route53/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date;x-amz-security-token, Signature="));
    assert_eq!(signed.session_token.as_deref(), Some("FwoGZXIvYXdz"));
}

#[tokio::test]
async fn route53_aggregates_apex_and_wildcard_txt_polls_insync_and_cleans_precisely() {
    let state = Arc::new(R53MockState {
        zones: vec![("Z_MAIN".into(), "example.com".into())],
        ..Default::default()
    });
    state.txts.lock().unwrap().insert(
        ("Z_MAIN".into(), "_acme-challenge.example.com".into()),
        vec!["existing-unrelated".into()],
    );
    let addr = spawn_mock_r53(r53_router(state.clone())).await;
    let config = r53_config(addr, None);
    let debug = format!("{config:?}");
    assert!(!debug.contains("SECRET_TEST_KEY"), "{debug}");
    assert!(!debug.contains("AKIA_TEST"), "{debug}");

    let client = Dns01Client::new(config).expect("r53 client");
    let groups = group_dns01_challenges(&[
        ("example.com".into(), "val-apex".into()),
        ("*.example.com".into(), "val-wild".into()),
    ]);
    assert_eq!(groups.len(), 1);
    let record = client.present_group(&groups[0]).await.expect("present");
    assert_eq!(
        state
            .txts
            .lock()
            .unwrap()
            .get(&("Z_MAIN".into(), "_acme-challenge.example.com".into()))
            .cloned(),
        Some(vec![
            "existing-unrelated".into(),
            "val-apex".into(),
            "val-wild".into()
        ])
    );
    assert_eq!(*state.change_polls.lock().unwrap().get("CHG1").unwrap(), 2);

    client.cleanup(&record).await.expect("cleanup");
    assert_eq!(
        state
            .txts
            .lock()
            .unwrap()
            .get(&("Z_MAIN".into(), "_acme-challenge.example.com".into()))
            .cloned(),
        Some(vec!["existing-unrelated".into()])
    );
    assert_eq!(*state.change_polls.lock().unwrap().get("CHG2").unwrap(), 2);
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
    assert_eq!(
        state
            .txts
            .lock()
            .unwrap()
            .get(&("Z_DELEG".into(), "_acme-challenge.app.acme-zone.net".into()))
            .cloned(),
        Some(vec!["delegated-val".into()])
    );
    client.cleanup(&record).await.expect("delegated cleanup");
    assert!(!state
        .txts
        .lock()
        .unwrap()
        .contains_key(&("Z_DELEG".into(), "_acme-challenge.app.acme-zone.net".into())));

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
