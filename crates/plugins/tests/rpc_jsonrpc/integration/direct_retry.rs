use kxed_plugins::http_client::{
    HttpClient, HttpClientConfig, HttpClientError, ProtocolRetryPolicy,
};
use kxed_plugins::rpc::jsonrpc::{JsonRpcClient, JsonRpcClientError, JsonRpcStrictResponseOptions};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const H2_PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

/// 启动本地明文 HTTP/2 服务端：对首个流回复 `RST_STREAM(REFUSED_STREAM)`，后续流回复给定 JSON 200 OK。
async fn spawn_h2_refused_first_stream_server(ok_body: &str) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let ok_body = Arc::<str>::from(ok_body);
    let hits_clone = Arc::clone(&hits);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let ok_body = Arc::clone(&ok_body);
            let hits = Arc::clone(&hits_clone);
            tokio::spawn(async move {
                let mut preface = [0u8; 24];
                if stream.read_exact(&mut preface).await.is_err() || preface != H2_PREFACE {
                    return;
                }
                let _ = stream.write_all(&[0, 0, 0, 0x04, 0x00, 0, 0, 0, 0]).await;
                let mut header = [0u8; 9];
                while stream.read_exact(&mut header).await.is_ok() {
                    let len = ((header[0] as usize) << 16)
                        | ((header[1] as usize) << 8)
                        | (header[2] as usize);
                    let frame_type = header[3];
                    let flags = header[4];
                    let stream_id =
                        u32::from_be_bytes([header[5] & 0x7f, header[6], header[7], header[8]]);
                    let mut payload = vec![0u8; len];
                    if len > 0 && stream.read_exact(&mut payload).await.is_err() {
                        break;
                    }
                    match frame_type {
                        0x04 if (flags & 0x01) == 0 => {
                            let _ = stream.write_all(&[0, 0, 0, 0x04, 0x01, 0, 0, 0, 0]).await;
                        }
                        0x06 if (flags & 0x01) == 0 && payload.len() == 8 => {
                            let mut ack = Vec::with_capacity(17);
                            ack.extend_from_slice(&[0, 0, 8, 0x06, 0x01, 0, 0, 0, 0]);
                            ack.extend_from_slice(&payload);
                            let _ = stream.write_all(&ack).await;
                        }
                        0x01 => {
                            let count = hits.fetch_add(1, Ordering::SeqCst) + 1;
                            if count == 1 {
                                let mut rst = [0u8; 13];
                                rst[2] = 4;
                                rst[3] = 0x03;
                                rst[5..9].copy_from_slice(&stream_id.to_be_bytes());
                                rst[9..13].copy_from_slice(&7u32.to_be_bytes());
                                let _ = stream.write_all(&rst).await;
                            } else {
                                // `:status: 200`（HPACK 静态表索引 8 = 0x88）
                                let mut resp_headers = [0u8; 10];
                                resp_headers[2] = 1;
                                resp_headers[3] = 0x01;
                                resp_headers[4] = 0x04;
                                resp_headers[5..9].copy_from_slice(&stream_id.to_be_bytes());
                                resp_headers[9] = 0x88;
                                let body = ok_body.as_bytes();
                                let mut data = Vec::with_capacity(9 + body.len());
                                data.extend_from_slice(&[
                                    (body.len() >> 16) as u8,
                                    (body.len() >> 8) as u8,
                                    body.len() as u8,
                                    0x00,
                                    0x01,
                                    (stream_id >> 24) as u8,
                                    (stream_id >> 16) as u8,
                                    (stream_id >> 8) as u8,
                                    stream_id as u8,
                                ]);
                                data.extend_from_slice(body);
                                let _ = stream.write_all(&resp_headers).await;
                                let _ = stream.write_all(&data).await;
                            }
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    (format!("http://{addr}"), hits)
}

#[tokio::test]
async fn jsonrpc_direct_internal_transport_disables_h2_refused_stream_retry_while_default_retries()
{
    let http = HttpClient::new(&HttpClientConfig::default())
        .unwrap()
        .with_http2_prior_knowledge()
        .unwrap();

    // 1. 直连内部变体默认启用 ProtocolRetryPolicy::Never：首个流 REFUSED_STREAM 后绝不重发，服务端计数严格为 1
    for (id, amount) in [
        ("d-1", 100),
        ("item0", 0),
        ("item1", 1),
        ("含引号\"", 2),
        ("id\\3", 3),
    ] {
        let result = json!({"jsonrpc":"2.0","id":id,"result":{"ok":true}});
        let (direct_url, direct_hits) =
            spawn_h2_refused_first_stream_server(&result.to_string()).await;
        let direct_client = JsonRpcClient::new(http.clone(), format!("{direct_url}/jsonrpc"))
            .with_direct_internal_transport()
            .with_strict_response(JsonRpcStrictResponseOptions::new());
        let direct_err = direct_client
            .call_raw_with_id(id, "wallet.debit", json!({ "amount": amount }))
            .await
            .unwrap_err();
        assert!(
            matches!(
                direct_err,
                JsonRpcClientError::Transport(HttpClientError::Transfer { .. })
            ),
            "expected transport error on REFUSED_STREAM with never policy, got {direct_err:?}"
        );
        assert_eq!(direct_hits.load(Ordering::SeqCst), 1, "{id}");
    }

    // 2. 共用同一个 HttpClient 实例，但默认策略走独立连接池键，保持 reqwest 既有 REFUSED_STREAM 自动重发行为
    let (default_url, default_hits) = spawn_h2_refused_first_stream_server(
        r#"{"jsonrpc":"2.0","id":"def-1","result":{"ok":true}}"#,
    )
    .await;
    let default_client = JsonRpcClient::new(http.clone(), format!("{default_url}/jsonrpc"));
    let default_res = default_client
        .call_raw_with_id("def-1", "wallet.ping", json!({}))
        .await
        .expect("default protocol retry should retry HTTP/2 REFUSED_STREAM");
    assert_eq!(default_res["ok"], true);
    assert_eq!(default_hits.load(Ordering::SeqCst), 2);

    // 3. HttpRequest 显式指定 ProtocolRetryPolicy::Never 同样只发 1 次且与默认池隔离
    let (req_url, req_hits) = spawn_h2_refused_first_stream_server(r#"{"ok":true}"#).await;
    let req_err = http
        .post(&format!("{req_url}/raw"))
        .protocol_retry(ProtocolRetryPolicy::Never)
        .json(&json!({ "op": "debit" }))
        .send()
        .await
        .unwrap_err();
    assert!(matches!(req_err, HttpClientError::Transfer { .. }));
    assert_eq!(req_hits.load(Ordering::SeqCst), 1);
}
