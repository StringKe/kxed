use super::mail::{self, Mailer, SendReceipt};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::testing::{TestApp, EVENT_LIMIT};
use kxed::tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use kxed::tokio::net::{TcpListener, TcpStream};
use kxed::{TaskId, TaskOutcome, TaskService};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

type Inbox = Arc<Mutex<Vec<String>>>;

/// 最小 SMTP 服务端：`RCPT TO` 按 `rcpt_reply` 应答，其余命令都接受，收到的 DATA 记进 inbox。
async fn smtp_server(rcpt_reply: &'static str) -> (SocketAddr, Inbox) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let inbox = Inbox::default();
    let received = inbox.clone();
    kxed::tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            kxed::tokio::spawn(session(stream, rcpt_reply, received.clone()));
        }
    });
    (address, inbox)
}

async fn session(stream: TcpStream, rcpt_reply: &'static str, inbox: Inbox) -> std::io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    write.write_all(b"220 fake ESMTP\r\n").await?;
    while let Some(line) = lines.next_line().await? {
        let command = line.to_ascii_uppercase();
        let reply = if command.starts_with("RCPT TO") {
            rcpt_reply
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
            "250 queued\r\n"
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
    let (address, inbox) = smtp_server("250 ok\r\n").await;
    mail::send_receipt(&mailer(address), 7, "ada@example.com")
        .await
        .unwrap();
    let delivered = inbox.lock().unwrap().join("");
    assert!(
        delivered.contains("Subject: Receipt for order 7"),
        "{delivered}"
    );
    assert!(delivered.contains("<receipt-7@example.com>"), "{delivered}");
}

#[kxed::tokio::test]
async fn a_permanent_rejection_settles_and_a_temporary_one_is_retried() {
    let (rejecting, _) = smtp_server("550 no such user\r\n").await;
    let error = mail::send_receipt(&mailer(rejecting), 1, "nobody@example.com")
        .await
        .unwrap_err();
    assert_eq!(error.status().as_u16(), 422);
    assert_eq!(error.code(), Some("recipient_rejected"));

    let (busy, _) = smtp_server("451 try again later\r\n").await;
    let error = mail::send_receipt(&mailer(busy), 1, "ada@example.com")
        .await
        .unwrap_err();
    assert_eq!(error.status().as_u16(), 503);
    assert_eq!(error.code(), Some("mail_unavailable"));

    let error = mail::send_receipt(&mailer(busy), 1, "not an address")
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some("invalid_recipient"));
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn an_order_receipt_is_sent_by_a_task() {
    let (address, inbox) = smtp_server("250 ok\r\n").await;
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
    let app = TestApp::start(super::app(loader, mailer(address)).unwrap())
        .await
        .unwrap();
    let response = app
        .post("/orders/42/receipt")
        .header("content-type", "application/json")
        .body(json!({ "email": "ada@example.com" }).to_string())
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
    assert!(inbox.lock().unwrap()[0].contains("Receipt for order 42"));
    app.shutdown().await.unwrap();
}
