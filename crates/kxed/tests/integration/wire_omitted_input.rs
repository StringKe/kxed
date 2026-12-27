//! HTTP、TCP、UDP 与 REST 在省略入参、空对象、显式 `null` 与路径参数上的对照验证。

use kxed::net::{TcpService, UdpService};
use kxed::prelude::*;
use kxed::testing::EVENT_LIMIT;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};

fn first_page() -> u32 {
    7
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate, ToSchema)]
struct Filter {
    #[serde(default = "first_page")]
    #[garde(range(min = 1))]
    page: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate, ToSchema)]
struct RequiredInput {
    #[garde(length(min = 1))]
    name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate, ToSchema)]
struct PathFilter {
    #[garde(skip)]
    id: u32,
    #[serde(default = "first_page")]
    #[garde(range(min = 1))]
    page: u32,
}

#[query(name = "wire_it.list", public)]
async fn wire_list(_ctx: &AppCtx, input: Filter) -> Result<u32, AppErr> {
    Ok(input.page)
}

#[query(name = "wire_it.unit", public)]
async fn wire_unit(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("ok".to_owned())
}

#[query(name = "wire_it.optional", public)]
async fn wire_optional(_ctx: &AppCtx, input: Option<Filter>) -> Result<Option<u32>, AppErr> {
    Ok(input.map(|filter| filter.page))
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate, ToSchema)]
#[serde(transparent)]
struct DynamicJson(#[garde(skip)] Value);

#[derive(Debug, Clone, Serialize, Deserialize, Validate, ToSchema)]
#[serde(transparent)]
struct ScalarU32(#[garde(skip)] u32);

#[query(name = "wire_it.dynamic", public)]
async fn wire_dynamic(_ctx: &AppCtx, input: DynamicJson) -> Result<Value, AppErr> {
    Ok(input.0)
}

#[query(name = "wire_it.required", public)]
async fn wire_required(_ctx: &AppCtx, input: RequiredInput) -> Result<String, AppErr> {
    Ok(input.name)
}

#[query(name = "wire_it.scalar", public)]
async fn wire_scalar(_ctx: &AppCtx, input: ScalarU32) -> Result<u32, AppErr> {
    Ok(input.0)
}

#[query(name = "wire_it.rest_get", get = "/wire-it/list", public)]
async fn wire_rest_get(_ctx: &AppCtx, input: Filter) -> Result<u32, AppErr> {
    Ok(input.page)
}

#[mutation(name = "wire_it.rest_post", post = "/wire-it/list", public)]
async fn wire_rest_post(_ctx: &AppCtx, input: Filter) -> Result<u32, AppErr> {
    Ok(input.page)
}

#[mutation(name = "wire_it.rest_path", post = "/wire-it/items/{id}", public)]
async fn wire_rest_path(_ctx: &AppCtx, input: PathFilter) -> Result<Value, AppErr> {
    Ok(json!({ "id": input.id, "page": input.page }))
}

fn encode_cbor(value: &Value) -> Vec<u8> {
    let mut data = Vec::new();
    ciborium::into_writer(value, &mut data).unwrap();
    data
}

async fn udp_call(socket: &UdpSocket, frame: Value) -> Value {
    socket.send(&encode_cbor(&frame)).await.unwrap();
    let mut buf = vec![0_u8; 65_536];
    let n = tokio::time::timeout(EVENT_LIMIT, socket.recv(&mut buf))
        .await
        .expect("udp reply arrives")
        .unwrap();
    ciborium::from_reader(&buf[..n]).unwrap()
}

async fn tcp_send(stream: &mut TcpStream, frame: Value) {
    let data = encode_cbor(&frame);
    stream.write_u32_le(data.len() as u32).await.unwrap();
    stream.write_all(&data).await.unwrap();
}

async fn tcp_read(stream: &mut TcpStream) -> Value {
    let len = tokio::time::timeout(EVENT_LIMIT, stream.read_u32_le())
        .await
        .expect("tcp frame length")
        .unwrap();
    let mut data = vec![0_u8; len as usize];
    tokio::time::timeout(EVENT_LIMIT, stream.read_exact(&mut data))
        .await
        .expect("tcp frame payload")
        .unwrap();
    ciborium::from_reader(data.as_slice()).unwrap()
}

async fn tcp_call(stream: &mut TcpStream, mut frame: Value) -> Value {
    frame["kind"] = json!("call");
    tcp_send(stream, frame).await;
    let first = tcp_read(stream).await;
    if first["kind"] == "item" {
        let done = tcp_read(stream).await;
        assert_eq!(done["kind"], "done");
    }
    first
}

async fn http_request(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    body: &str,
) -> (u16, Value) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let content_type = if method == "POST" {
        "Content-Type: application/json\r\n"
    } else {
        ""
    };
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nSec-Fetch-Site: same-origin\r\n{content_type}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = String::new();
    tokio::time::timeout(EVENT_LIMIT, stream.read_to_string(&mut raw))
        .await
        .expect("http response")
        .unwrap();
    let (head, payload) = raw.split_once("\r\n\r\n").expect("http split");
    let status = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let json_body: Value = serde_json::from_str(payload).unwrap();
    (status, json_body)
}

fn build_call(corr: u64, name: &str, arg: &str) -> Value {
    let mut value = json!({ "corr": corr, "name": name });
    if !arg.is_empty() {
        value["input"] = serde_json::from_str(arg).unwrap();
    }
    value
}

async fn start_app() -> kxed::app::Running {
    App::new()
        .config(crate::ephemeral::config())
        .udp("wire", UdpService::procedures())
        .tcp("wire", TcpService::procedures())
        .start()
        .await
        .expect("start")
}

#[tokio::test(flavor = "multi_thread")]
async fn omitted_input_matches_across_http_tcp_and_udp_while_explicit_null_is_rejected() {
    let running = start_app().await;
    let http_addr = running.http_addr();
    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    udp.connect(running.udp_addr("wire").unwrap())
        .await
        .unwrap();
    let mut tcp = TcpStream::connect(running.tcp_addr("wire").unwrap())
        .await
        .unwrap();
    tcp_send(&mut tcp, json!({ "kind": "auth" })).await;

    let cases = [
        (1, "", Ok(json!(7))),
        (2, "{}", Ok(json!(7))),
        (3, "null", Err(400)),
        (4, r#"{"page":9}"#, Ok(json!(9))),
    ];
    for (corr, arg, expected) in cases {
        let (http_status, http_body) =
            http_request(http_addr, "POST", "/_rpc/wire_it.list", arg).await;
        let udp_reply = udp_call(&udp, build_call(corr, "wire_it.list", arg)).await;
        let tcp_reply = tcp_call(&mut tcp, build_call(corr, "wire_it.list", arg)).await;
        match expected {
            Ok(value) => {
                assert_eq!(http_status, 200, "http arg={arg:?} body={http_body}");
                assert_eq!(http_body, value, "http arg={arg:?}");
                assert_eq!(
                    udp_reply["kind"], "item",
                    "udp arg={arg:?} reply={udp_reply}"
                );
                assert_eq!(udp_reply["payload"], value, "udp arg={arg:?}");
                assert_eq!(
                    tcp_reply["kind"], "item",
                    "tcp arg={arg:?} reply={tcp_reply}"
                );
                assert_eq!(tcp_reply["payload"], value, "tcp arg={arg:?}");
            }
            Err(status) => {
                assert_eq!(http_status, status, "http arg={arg:?} body={http_body}");
                assert_eq!(http_body["error"], "invalid_json", "http arg={arg:?}");
                assert_eq!(
                    udp_reply["kind"], "error",
                    "udp arg={arg:?} reply={udp_reply}"
                );
                assert_eq!(udp_reply["payload"]["status"], status, "udp arg={arg:?}");
                assert_eq!(
                    udp_reply["payload"]["error"], "invalid_json",
                    "udp arg={arg:?}"
                );
                assert_eq!(
                    tcp_reply["kind"], "error",
                    "tcp arg={arg:?} reply={tcp_reply}"
                );
                assert_eq!(tcp_reply["payload"]["status"], status, "tcp arg={arg:?}");
                assert_eq!(
                    tcp_reply["payload"]["error"], "invalid_json",
                    "tcp arg={arg:?}"
                );
            }
        }
    }

    drop(tcp);
    drop(udp);
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn other_input_types_and_rest_path_params_distinguish_omitted_from_explicit_null() {
    let running = start_app().await;
    let http_addr = running.http_addr();
    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    udp.connect(running.udp_addr("wire").unwrap())
        .await
        .unwrap();
    let mut tcp = TcpStream::connect(running.tcp_addr("wire").unwrap())
        .await
        .unwrap();
    tcp_send(&mut tcp, json!({ "kind": "auth" })).await;

    let mut corr = 10_u64;
    let matrix = [
        ("wire_it.unit", "", Ok(json!("ok"))),
        ("wire_it.unit", "{}", Ok(json!("ok"))),
        ("wire_it.unit", "null", Ok(json!("ok"))),
        ("wire_it.optional", "", Ok(Value::Null)),
        ("wire_it.optional", "null", Ok(Value::Null)),
        ("wire_it.optional", r#"{"page":5}"#, Ok(json!(5))),
        ("wire_it.dynamic", "", Ok(Value::Null)),
        ("wire_it.dynamic", "null", Ok(Value::Null)),
        ("wire_it.dynamic", "[1,2]", Ok(json!([1, 2]))),
        ("wire_it.required", "", Err(400)),
        ("wire_it.required", "{}", Err(400)),
        ("wire_it.required", "null", Err(400)),
        ("wire_it.required", r#"{"name":"ok"}"#, Ok(json!("ok"))),
        ("wire_it.scalar", "", Err(400)),
        ("wire_it.scalar", "null", Err(400)),
        ("wire_it.scalar", "42", Ok(json!(42))),
    ];
    for (name, arg, expected) in matrix {
        corr += 1;
        let path = format!("/_rpc/{name}");
        let (http_status, http_body) = http_request(http_addr, "POST", &path, arg).await;
        let udp_reply = udp_call(&udp, build_call(corr, name, arg)).await;
        let tcp_reply = tcp_call(&mut tcp, build_call(corr, name, arg)).await;
        match expected {
            Ok(value) => {
                assert_eq!(http_status, 200, "http {name} arg={arg:?} body={http_body}");
                assert_eq!(http_body, value, "http {name} arg={arg:?}");
                assert_eq!(
                    udp_reply["kind"], "item",
                    "udp {name} arg={arg:?} {udp_reply}"
                );
                assert_eq!(udp_reply["payload"], value, "udp {name} arg={arg:?}");
                assert_eq!(
                    tcp_reply["kind"], "item",
                    "tcp {name} arg={arg:?} {tcp_reply}"
                );
                assert_eq!(tcp_reply["payload"], value, "tcp {name} arg={arg:?}");
            }
            Err(status) => {
                assert_eq!(
                    http_status, status,
                    "http {name} arg={arg:?} body={http_body}"
                );
                assert_eq!(
                    http_body["error"], "invalid_json",
                    "http {name} arg={arg:?}"
                );
                assert_eq!(
                    udp_reply["kind"], "error",
                    "udp {name} arg={arg:?} {udp_reply}"
                );
                assert_eq!(
                    udp_reply["payload"]["status"], status,
                    "udp {name} arg={arg:?}"
                );
                assert_eq!(
                    tcp_reply["kind"], "error",
                    "tcp {name} arg={arg:?} {tcp_reply}"
                );
                assert_eq!(
                    tcp_reply["payload"]["status"], status,
                    "tcp {name} arg={arg:?}"
                );
            }
        }
    }

    assert_eq!(
        http_request(http_addr, "GET", "/wire-it/list", "").await,
        (200, json!(7))
    );
    assert_eq!(
        http_request(http_addr, "GET", "/wire-it/list?page=9", "").await,
        (200, json!(9))
    );
    assert_eq!(
        http_request(http_addr, "POST", "/wire-it/list", "").await,
        (200, json!(7))
    );
    assert_eq!(
        http_request(http_addr, "POST", "/wire-it/list", "{}").await,
        (200, json!(7))
    );
    let (null_post_status, null_post_body) =
        http_request(http_addr, "POST", "/wire-it/list", "null").await;
    assert_eq!(null_post_status, 400, "{null_post_body}");
    assert_eq!(null_post_body["error"], "invalid_json");

    assert_eq!(
        http_request(http_addr, "POST", "/wire-it/items/42", "").await,
        (200, json!({ "id": 42, "page": 7 }))
    );
    assert_eq!(
        http_request(http_addr, "POST", "/wire-it/items/42", r#"{"page":9}"#).await,
        (200, json!({ "id": 42, "page": 9 }))
    );
    let (null_path_status, null_path_body) =
        http_request(http_addr, "POST", "/wire-it/items/42", "null").await;
    assert_eq!(null_path_status, 400, "{null_path_body}");
    assert_eq!(null_path_body["error"], "invalid_json");

    drop(tcp);
    drop(udp);
    running.shutdown().await.unwrap();
}
