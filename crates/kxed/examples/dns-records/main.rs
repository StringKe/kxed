//! DNS 记录写入与核验示例：对进程内 mock Cloudflare 服务写入记录，对本地 UDP DNS 服务器核验 CNAME 链，不需要真实云凭据或公网。

use kxed::http::CoreRouter as Router;
use kxed::http::HeaderMap;
use kxed::http::extract::Json;
use kxed::http::extract::{Path, Query};
use kxed::http::router::{get, put};
use kxed::plugins::dns::{
    CloudflareConfig, DnsDeleteOutcome, DnsOwner, DnsRecordClient, DnsRecordData, DnsRecordKey,
    DnsRecordSpec, DnsRecordType, DnsVerdict, DnsVerifier, DnsVerifyOptions, DnsVerifyTarget,
    DnsWriteOutcome,
};
use kxed::serde_json::{Value, json};
use kxed_core::http::extract::State;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct CfState {
    records: Mutex<Vec<Value>>,
    seq: Mutex<u32>,
}

fn envelope(result: Value) -> (kxed::http::StatusCode, Json<Value>) {
    (
        kxed::http::StatusCode::OK,
        Json(json!({"success": true, "result": result, "errors": []})),
    )
}

async fn cf_zones(
    Query(q): Query<HashMap<String, String>>,
) -> (kxed::http::StatusCode, Json<Value>) {
    let found = q.get("name").map(String::as_str) == Some("example.com");
    envelope(if found {
        json!([{"id": "zone-demo"}])
    } else {
        json!([])
    })
}

async fn cf_list(
    State(state): State<Arc<CfState>>,
    Query(q): Query<HashMap<String, String>>,
) -> (kxed::http::StatusCode, Json<Value>) {
    let name = q.get("name").cloned().unwrap_or_default();
    let records: Vec<Value> = state
        .records
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r["name"] == name)
        .cloned()
        .collect();
    envelope(json!(records))
}

async fn cf_create(
    State(state): State<Arc<CfState>>,
    headers: HeaderMap,
    Json(mut body): Json<Value>,
) -> (kxed::http::StatusCode, Json<Value>) {
    if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer demo-token") {
        return (
            kxed::http::StatusCode::FORBIDDEN,
            Json(json!({"success": false, "errors": [{"code": 10000, "message": "bad token"}]})),
        );
    }
    let id = {
        let mut seq = state.seq.lock().unwrap();
        *seq += 1;
        format!("rec-{seq}")
    };
    body["id"] = json!(id);
    state.records.lock().unwrap().push(body);
    envelope(json!({"id": id}))
}

async fn cf_update(
    State(state): State<Arc<CfState>>,
    Path((_zone, id)): Path<(String, String)>,
    Json(mut body): Json<Value>,
) -> (kxed::http::StatusCode, Json<Value>) {
    body["id"] = json!(id);
    for slot in state.records.lock().unwrap().iter_mut() {
        if slot["id"] == id.as_str() {
            *slot = body.clone();
        }
    }
    envelope(json!({"id": id}))
}

async fn cf_delete(
    State(state): State<Arc<CfState>>,
    Path((_zone, id)): Path<(String, String)>,
) -> (kxed::http::StatusCode, Json<Value>) {
    state
        .records
        .lock()
        .unwrap()
        .retain(|r| r["id"] != id.as_str());
    envelope(json!({"id": id}))
}

fn owner_of(marker: &str) -> DnsOwner {
    DnsOwner::new(marker).expect("owner marker")
}

fn encode_name(out: &mut Vec<u8>, name: &str) {
    for label in name.trim_end_matches('.').split('.') {
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
}

fn parse_question(packet: &[u8]) -> Option<(u16, String, u16, usize)> {
    if packet.len() < 12 {
        return None;
    }
    let id = u16::from_be_bytes([packet[0], packet[1]]);
    let mut pos = 12;
    let mut labels = Vec::new();
    while pos < packet.len() && packet[pos] != 0 {
        let len = packet[pos] as usize;
        let label = packet.get(pos + 1..pos + 1 + len)?;
        labels.push(String::from_utf8_lossy(label).into_owned());
        pos += len + 1;
    }
    let qtype = u16::from_be_bytes([*packet.get(pos + 1)?, *packet.get(pos + 2)?]);
    Some((id, labels.join(".").to_ascii_lowercase(), qtype, pos + 5))
}

fn answer_query(packet: &[u8]) -> Vec<u8> {
    let cnames: &[(&str, &str)] = &[
        ("www.customer.example", "edge.vendor.example"),
        ("edge.vendor.example", "target.vendor.example"),
    ];
    let Some((id, qname, qtype, question_end)) = parse_question(packet) else {
        return Vec::new();
    };
    let question = &packet[12..question_end];
    let target = cnames
        .iter()
        .find(|(name, _)| *name == qname)
        .map(|(_, t)| *t);
    let address: Option<Ipv4Addr> =
        (qname == "target.vendor.example").then(|| Ipv4Addr::new(203, 0, 113, 10));
    let mut out = Vec::new();
    out.extend_from_slice(&id.to_be_bytes());
    let answered = (qtype == 5 && target.is_some()) || (qtype == 1 && address.is_some());
    let known = target.is_some() || address.is_some();
    let flags: u16 = if known { 0x8180 } else { 0x8183 };
    out.extend_from_slice(&flags.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&u16::from(answered).to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(question);
    if answered {
        out.extend_from_slice(&[0xc0, 0x0c]);
        out.extend_from_slice(&qtype.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&60u32.to_be_bytes());
        let mut rdata = Vec::new();
        if qtype == 5 {
            encode_name(&mut rdata, target.unwrap_or(""));
        } else {
            rdata.extend_from_slice(&address.map(|ip| ip.octets()).unwrap_or([0, 0, 0, 0]));
        }
        out.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        out.extend_from_slice(&rdata);
    }
    out
}

async fn serve_dns() -> SocketAddr {
    let socket = kxed::tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("bind udp");
    let addr = socket.local_addr().expect("dns addr");
    kxed::tokio::spawn(async move {
        let mut buf = [0u8; 512];
        while let Ok((len, peer)) = socket.recv_from(&mut buf).await {
            let reply = answer_query(&buf[..len]);
            if !reply.is_empty() {
                let _ = socket.send_to(&reply, peer).await;
            }
        }
    });
    addr
}

#[kxed::tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let state = Arc::new(CfState::default());
    let app = Router::new()
        .route("/zones", get(cf_zones))
        .route("/zones/{zone}/dns_records", get(cf_list).post(cf_create))
        .route(
            "/zones/{zone}/dns_records/{id}",
            put(cf_update).delete(cf_delete),
        )
        .with_state(state.clone());
    let listener = kxed::tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let cf_addr = listener.local_addr()?;
    kxed::tokio::spawn(async move {
        let _ = kxed::http::serve(listener, app).await;
    });

    let owner = owner_of("gw-websites:42");
    let client = DnsRecordClient::cloudflare(
        CloudflareConfig::new("demo-token").with_api_base_url(format!("http://{cf_addr}")),
    )?;
    let spec = DnsRecordSpec::new(
        "www.example.com",
        DnsRecordData::A(vec![Ipv4Addr::new(203, 0, 113, 7)]),
        owner.clone(),
    )
    .with_proxied(true);
    println!("首次写入: {:?}", client.upsert(&spec).await?);
    println!("重复写入: {:?}", client.upsert(&spec).await?);
    assert_eq!(client.upsert(&spec).await?, DnsWriteOutcome::Unchanged);

    state.records.lock().unwrap().push(json!({
        "id": "foreign", "type": "A", "name": "api.example.com", "content": "198.51.100.1",
        "ttl": 300, "proxied": false, "comment": "other-team"
    }));
    let foreign = DnsRecordSpec::new(
        "api.example.com",
        DnsRecordData::A(vec![Ipv4Addr::new(203, 0, 113, 8)]),
        owner.clone(),
    );
    let err = client.upsert(&foreign).await.expect_err("他人记录必须冲突");
    println!("他人记录: {} ({})", err, err.code());
    assert_eq!(err.code(), "dns_conflict");

    let key = DnsRecordKey::new("www.example.com", DnsRecordType::A);
    println!("删除自家记录: {:?}", client.delete(&key, &owner).await?);
    assert_eq!(client.delete(&key, &owner).await?, DnsDeleteOutcome::Absent);

    let dns_addr = serve_dns().await;
    let verifier = DnsVerifier::new(
        DnsVerifyOptions::default()
            .with_upstreams(vec![dns_addr])
            .with_timeout(Duration::from_millis(500))
            .with_attempts(1),
    )?;
    let report = verifier
        .verify(
            "www.customer.example",
            &DnsVerifyTarget::Cname("target.vendor.example".into()),
        )
        .await?;
    println!(
        "CNAME 核验: {:?}，共 {} 跳",
        report.verdict,
        report.hops.len()
    );
    assert_eq!(report.verdict, DnsVerdict::Matched);
    let by_address = verifier
        .verify(
            "www.customer.example",
            &DnsVerifyTarget::Addresses(vec![IpAddr::from(Ipv4Addr::new(203, 0, 113, 10))]),
        )
        .await?;
    println!(
        "A 记录核验: {:?}，地址 {:?}",
        by_address.verdict, by_address.addresses
    );
    assert_eq!(by_address.verdict, DnsVerdict::Matched);
    println!("示例完成：全部经本地 mock 服务验证。");
    Ok(())
}
