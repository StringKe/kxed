//! 对方 DNS 核验：对本地 UDP DNS 服务器验证 CNAME 链逐跳解析、成环、超跳数、NXDOMAIN 与不缓存。

use hickory_resolver::proto::op::{Message, MessageType, OpCode, ResponseCode};
use hickory_resolver::proto::rr::rdata::{A, AAAA, CNAME};
use hickory_resolver::proto::rr::{Name, RData, Record, RecordType};
use kxed_plugins::dns::{
    DnsError, DnsHopResult, DnsVerdict, DnsVerifier, DnsVerifyOptions, DnsVerifyTarget,
};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Zone {
    cnames: HashMap<String, String>,
    addresses: HashMap<String, Vec<IpAddr>>,
}

type SharedZone = Arc<Mutex<Zone>>;

fn name(raw: &str) -> Name {
    Name::from_ascii(format!("{raw}.")).expect("name")
}

async fn spawn_dns(zone: SharedZone) -> SocketAddr {
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = socket.local_addr().expect("addr");
    tokio::spawn(async move {
        let mut buf = [0u8; 1500];
        while let Ok((len, peer)) = socket.recv_from(&mut buf).await {
            let Ok(request) = Message::from_vec(&buf[..len]) else {
                continue;
            };
            let mut response = Message::response(request.metadata.id, OpCode::Query);
            response.metadata.message_type = MessageType::Response;
            response.metadata.recursion_desired = request.metadata.recursion_desired;
            response.metadata.recursion_available = true;
            for query in &request.queries {
                response.add_query(query.clone());
                let qname = query
                    .name()
                    .to_ascii()
                    .trim_end_matches('.')
                    .to_ascii_lowercase();
                let zone = zone.lock().unwrap();
                let known = zone.cnames.contains_key(&qname) || zone.addresses.contains_key(&qname);
                if !known {
                    response.metadata.response_code = ResponseCode::NXDomain;
                    continue;
                }
                if let Some(target) = zone.cnames.get(&qname) {
                    response.add_answer(Record::from_rdata(
                        query.name().clone(),
                        60,
                        RData::CNAME(CNAME(name(target))),
                    ));
                    continue;
                }
                for ip in zone.addresses.get(&qname).into_iter().flatten() {
                    match (query.query_type(), ip) {
                        (RecordType::A, IpAddr::V4(v4)) => {
                            response.add_answer(Record::from_rdata(
                                query.name().clone(),
                                60,
                                RData::A(A(*v4)),
                            ));
                        }
                        (RecordType::AAAA, IpAddr::V6(v6)) => {
                            response.add_answer(Record::from_rdata(
                                query.name().clone(),
                                60,
                                RData::AAAA(AAAA(*v6)),
                            ));
                        }
                        _ => {}
                    }
                }
            }
            let _ = socket
                .send_to(&response.to_vec().expect("encode"), peer)
                .await;
        }
    });
    addr
}

fn zone_with(cnames: &[(&str, &str)], addresses: &[(&str, &str)]) -> SharedZone {
    let zone = Zone {
        cnames: cnames
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
        addresses: addresses
            .iter()
            .map(|(n, ip)| (n.to_string(), vec![ip.parse().unwrap()]))
            .collect(),
    };
    Arc::new(Mutex::new(zone))
}

async fn verifier(zone: SharedZone, max_hops: usize) -> DnsVerifier {
    let addr = spawn_dns(zone).await;
    DnsVerifier::new(
        DnsVerifyOptions::default()
            .with_upstreams(vec![addr])
            .with_max_hops(max_hops)
            .with_timeout(Duration::from_millis(500))
            .with_attempts(1),
    )
    .expect("verifier")
}

fn cname(target: &str) -> DnsVerifyTarget {
    DnsVerifyTarget::Cname(target.to_owned())
}

#[tokio::test]
async fn follows_cname_chain_hop_by_hop_until_expected_target() {
    let zone = zone_with(
        &[
            ("www.customer.com", "edge.vendor.net"),
            ("edge.vendor.net", "d111.cloudfront.net"),
        ],
        &[("d111.cloudfront.net", "203.0.113.10")],
    );
    let v = verifier(zone, 8).await;
    let report = v
        .verify("WWW.customer.com.", &cname("d111.cloudfront.net"))
        .await
        .unwrap();
    assert!(report.is_match(), "{report:?}");
    assert_eq!(report.hops.len(), 2);
    assert_eq!(report.hops[0].name, "www.customer.com");
    assert_eq!(
        report.hops[0].result,
        DnsHopResult::Cname("edge.vendor.net".into())
    );
    assert_eq!(
        report.hops[1].result,
        DnsHopResult::Cname("d111.cloudfront.net".into())
    );
}

#[tokio::test]
async fn pointing_elsewhere_is_a_mismatch_with_full_chain() {
    let zone = zone_with(
        &[("www.customer.com", "other.example.net")],
        &[("other.example.net", "198.51.100.5")],
    );
    let v = verifier(zone, 8).await;
    let report = v
        .verify("www.customer.com", &cname("d111.cloudfront.net"))
        .await
        .unwrap();
    assert_eq!(report.verdict, DnsVerdict::Mismatch);
    assert_eq!(
        report.addresses,
        vec!["198.51.100.5".parse::<IpAddr>().unwrap()]
    );
    assert_eq!(report.hops.len(), 2);
    assert_eq!(
        report.hops[1].result,
        DnsHopResult::Addresses(vec!["198.51.100.5".parse().unwrap()])
    );
}

#[tokio::test]
async fn address_targets_must_cover_every_resolved_address() {
    let zone = zone_with(
        &[("www.customer.com", "lb.vendor.net")],
        &[("lb.vendor.net", "203.0.113.10")],
    );
    let v = verifier(zone, 8).await;
    let ok = DnsVerifyTarget::Addresses(vec![
        "203.0.113.10".parse().unwrap(),
        "203.0.113.11".parse().unwrap(),
    ]);
    assert!(v.verify("www.customer.com", &ok).await.unwrap().is_match());
    let wrong = DnsVerifyTarget::Addresses(vec!["203.0.113.99".parse().unwrap()]);
    assert_eq!(
        v.verify("www.customer.com", &wrong).await.unwrap().verdict,
        DnsVerdict::Mismatch
    );
}

#[tokio::test]
async fn loops_long_chains_and_missing_names_are_reported() {
    let zone = zone_with(
        &[
            ("a.loop.com", "b.loop.com"),
            ("b.loop.com", "a.loop.com"),
            ("h0.chain.com", "h1.chain.com"),
            ("h1.chain.com", "h2.chain.com"),
            ("h2.chain.com", "h3.chain.com"),
            ("h3.chain.com", "h4.chain.com"),
            ("h4.chain.com", "h5.chain.com"),
        ],
        &[
            ("h5.chain.com", "203.0.113.1"),
            ("bare.example.com", "203.0.113.2"),
        ],
    );
    let v = verifier(zone, 3).await;
    let target = cname("d111.cloudfront.net");
    assert_eq!(
        v.verify("a.loop.com", &target).await.unwrap().verdict,
        DnsVerdict::Loop
    );
    let long = v.verify("h0.chain.com", &target).await.unwrap();
    assert_eq!(long.verdict, DnsVerdict::TooManyHops);
    assert_eq!(long.hops.len(), 3);
    let missing = v.verify("nope.example.com", &target).await.unwrap();
    assert_eq!(missing.verdict, DnsVerdict::NxDomain);
    assert_eq!(missing.hops[0].result, DnsHopResult::NxDomain);
    let addr_target = DnsVerifyTarget::Addresses(vec!["203.0.113.2".parse().unwrap()]);
    assert!(
        v.verify("bare.example.com", &addr_target)
            .await
            .unwrap()
            .is_match()
    );
}

#[tokio::test]
async fn answers_are_never_cached_between_verifications() {
    let zone = zone_with(
        &[("www.customer.com", "old.vendor.net")],
        &[("old.vendor.net", "203.0.113.1")],
    );
    let v = verifier(zone.clone(), 8).await;
    let target = cname("new.vendor.net");
    assert_eq!(
        v.verify("www.customer.com", &target).await.unwrap().verdict,
        DnsVerdict::Mismatch
    );
    zone.lock()
        .unwrap()
        .cnames
        .insert("www.customer.com".into(), "new.vendor.net".into());
    assert!(
        v.verify("www.customer.com", &target)
            .await
            .unwrap()
            .is_match()
    );
}

#[tokio::test]
async fn unreachable_upstream_is_resolver_failed_and_bad_input_is_rejected() {
    let silent = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let v = DnsVerifier::new(
        DnsVerifyOptions::default()
            .with_upstreams(vec![silent.local_addr().unwrap()])
            .with_timeout(Duration::from_millis(200))
            .with_attempts(1),
    )
    .unwrap();
    let report = v
        .verify("www.customer.com", &cname("x.example.net"))
        .await
        .unwrap();
    assert!(
        matches!(report.verdict, DnsVerdict::ResolverFailed(_)),
        "{report:?}"
    );
    assert!(matches!(
        v.verify("bad name", &cname("x.example.net")).await,
        Err(DnsError::Invalid(_))
    ));
    assert!(matches!(
        v.verify("www.customer.com", &DnsVerifyTarget::Addresses(Vec::new()))
            .await,
        Err(DnsError::Invalid(_))
    ));
    assert!(DnsVerifier::new(DnsVerifyOptions::default().with_upstreams(Vec::new())).is_err());
}
