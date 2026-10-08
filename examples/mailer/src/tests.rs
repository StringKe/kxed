use super::access;
use super::mail::{self, Mailer, SendReceipt};
use kxed::plugins::auth::install_crypto_provider;
use kxed::plugins::auth::jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::testing::{TestApp, EVENT_LIMIT};
use kxed::tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use kxed::tokio::net::{TcpListener, TcpStream};
use kxed::{TaskId, TaskOutcome, TaskService};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

type Inbox = Arc<Mutex<Vec<String>>>;

const JWT_KEY: &str = "bWFpbGVyLXRlc3Qta2V5LW1haWxlci10ZXN0LWtleS0zMg==";

#[derive(Clone, Copy)]
struct Replies {
    rcpt: &'static str,
    /// `None` 表示读完 DATA 后不应答直接断开，模拟邮件可能已收下而确认丢失。
    data: Option<&'static str>,
}

const ACCEPT: Replies = Replies {
    rcpt: "250 ok\r\n",
    data: Some("250 queued\r\n"),
};

/// 最小 SMTP 服务端：`RCPT TO` 与 DATA 结束按 `replies` 应答，其余命令都接受，收到的 DATA 记进 inbox。
async fn smtp_server(replies: Replies) -> (SocketAddr, Inbox) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let inbox = Inbox::default();
    let received = inbox.clone();
    kxed::tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            kxed::tokio::spawn(session(stream, replies, received.clone()));
        }
    });
    (address, inbox)
}

async fn session(stream: TcpStream, replies: Replies, inbox: Inbox) -> std::io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    write.write_all(b"220 fake ESMTP\r\n").await?;
    while let Some(line) = lines.next_line().await? {
        let command = line.to_ascii_uppercase();
        let reply = if command.starts_with("RCPT TO") {
            replies.rcpt
        } else if command == "DATA" {
            write.write_all(b"354 end with <CRLF>.<CRLF>\r\n").await?;
            let mut data = String::new();
            while let Some(line) = lines.next_line().await? {
                if line == "." {
                    break;
                }
                data.push_str(&line);
                data.push('\n');
            }
            inbox.lock().unwrap().push(data);
            match replies.data {
                Some(reply) => reply,
                None => return Ok(()),
            }
        } else if command == "QUIT" {
            write.write_all(b"221 bye\r\n").await?;
            return Ok(());
        } else {
            "250 ok\r\n"
        };
        write.write_all(reply.as_bytes()).await?;
    }
    Ok(())
}

fn mailer(address: SocketAddr) -> Mailer {
    Mailer::builder_dangerous(address.ip().to_string())
        .port(address.port())
        .build()
}

#[kxed::tokio::test]
async fn an_accepted_receipt_carries_a_stable_message_id() {
    let (address, inbox) = smtp_server(ACCEPT).await;
    mail::send_receipt(&mailer(address), "3", 7, "ada@example.com")
        .await
        .unwrap();
    let delivered = inbox.lock().unwrap().join("");
    assert!(
        delivered.contains("Subject: Receipt for order 7"),
        "{delivered}"
    );
    assert!(
        delivered.contains("<receipt-3-7@example.com>"),
        "{delivered}"
    );
}

#[kxed::tokio::test]
async fn smtp_failures_map_to_their_retry_class() {
    let rejecting = Replies {
        rcpt: "550 no such user\r\n",
        ..ACCEPT
    };
    let (address, _) = smtp_server(rejecting).await;
    let error = mail::send_receipt(&mailer(address), "1", 1, "nobody@example.com")
        .await
        .unwrap_err();
    assert_eq!(error.status().as_u16(), 422);
    assert_eq!(error.code(), Some("recipient_rejected"));

    let busy = Replies {
        rcpt: "451 try again later\r\n",
        ..ACCEPT
    };
    let (address, _) = smtp_server(busy).await;
    let error = mail::send_receipt(&mailer(address), "1", 1, "ada@example.com")
        .await
        .unwrap_err();
    assert_eq!(error.status().as_u16(), 503);
    assert_eq!(error.code(), Some("mail_unavailable"));

    let error = mail::send_receipt(&mailer(address), "1", 1, "not an address")
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some("invalid_recipient"));

    let dropping = Replies {
        data: None,
        ..ACCEPT
    };
    let (address, inbox) = smtp_server(dropping).await;
    let error = mail::send_receipt(&mailer(address), "1", 1, "ada@example.com")
        .await
        .unwrap_err();
    assert_eq!(error.status().as_u16(), 502);
    assert_eq!(error.code(), Some("mail_interrupted"));
    assert_eq!(
        inbox.lock().unwrap().len(),
        1,
        "the server took the message"
    );
}

async fn start(address: SocketAddr) -> TestApp {
    let mut loader = ConfigLoader::testing();
    for path in [
        "server.http.bind",
        "fabric.cluster.bind",
        "fabric.gossip.bind",
    ] {
        loader = loader.with_override(path, "127.0.0.1:0").unwrap();
    }
    let loader = loader
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap();
    TestApp::start(super::app(loader, mailer(address), JWT_KEY).unwrap())
        .await
        .unwrap()
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_receipt_goes_to_the_requesters_own_address() {
    let (address, inbox) = smtp_server(ACCEPT).await;
    let app = start(address).await;
    let token = access::sign(JWT_KEY, "5", "ada@example.com").unwrap();
    let response = app
        .post("/orders/42/receipt")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(json!({ "email": "victim@example.com" }).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 202);
    let body: Value = kxed::serde_json::from_str(&response.text().await.unwrap()).unwrap();
    let id: TaskId = body["task_id"].as_str().unwrap().parse().unwrap();
    let handle = app
        .app()
        .require_state::<TaskService>()
        .unwrap()
        .lookup::<SendReceipt>(id)
        .await
        .unwrap();
    let outcome = kxed::tokio::time::timeout(EVENT_LIMIT, handle.result())
        .await
        .expect("the receipt task settles")
        .unwrap();
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Succeeded(())),
        "{outcome:?}"
    );
    let delivered = inbox.lock().unwrap()[0].clone();
    assert!(delivered.contains("Receipt for order 42"), "{delivered}");
    assert!(delivered.contains("ada@example.com"), "{delivered}");
    assert!(!delivered.contains("victim@example.com"), "{delivered}");
    app.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_request_without_an_email_bearing_token_sends_nothing() {
    let (address, inbox) = smtp_server(ACCEPT).await;
    let app = start(address).await;
    let anonymous = app.post("/orders/42/receipt").send().await.unwrap();
    assert_eq!(anonymous.status().as_u16(), 401);

    let expires = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 600;
    let claims =
        json!({ "iss": access::ISSUER, "aud": access::AUDIENCE, "sub": "5", "exp": expires });
    install_crypto_provider();
    let key = EncodingKey::from_base64_secret(JWT_KEY).unwrap();
    let without_email = encode(&Header::new(Algorithm::HS256), &claims, &key).unwrap();
    let response = app
        .post("/orders/42/receipt")
        .header("authorization", format!("Bearer {without_email}"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 401);
    assert!(inbox.lock().unwrap().is_empty());
    app.shutdown().await.unwrap();
}
