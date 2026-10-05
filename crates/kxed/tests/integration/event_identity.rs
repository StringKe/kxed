use futures_util::StreamExt;
use kxed::prelude::*;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const UID: &[u8] = b"same-event-user";
const TOPIC: &str = "same-event-topic";
static FIRST_HITS: AtomicUsize = AtomicUsize::new(0);
static SECOND_HITS: AtomicUsize = AtomicUsize::new(0);

mod first {
    use super::*;

    #[event]
    pub struct Same {
        pub first: u32,
    }

    #[on(Same)]
    async fn observe(event: Same) {
        FIRST_HITS.fetch_add(event.first as usize, Ordering::SeqCst);
    }
}

/// 同一 crate 里的同名类型缺省 identity 与 WebSocket `kind` 都相同，启动期拒绝；
/// 第二个用 `identity` 与 `name` 各给一个不同的值。
mod second {
    use super::*;

    #[event(identity = "integration.second.Same", name = "second.Same")]
    pub struct Same {
        pub second: u32,
    }

    #[on(Same)]
    async fn observe(event: Same) {
        SECOND_HITS.fetch_add(event.second as usize, Ordering::SeqCst);
    }
}

async fn websocket(mut socket: Ws, ctx: ConnCtx) -> Result<(), AppErr> {
    ctx.bind(Uid(Bytes::from_static(UID)))?;
    ctx.join(TOPIC)?;
    socket.send(first::Same { first: 11 })?;
    socket.send(second::Same { second: 12 })?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn next_json(socket: &mut WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>) -> Value {
    let message = tokio::time::timeout(Duration::from_secs(1), socket.next())
        .await
        .expect("WebSocket message timeout")
        .expect("WebSocket stream ended")
        .expect("WebSocket read");
    assert!(message.is_text());
    serde_json::from_str(message.to_text().unwrap()).expect("Event JSON")
}

fn assert_wire(json: Value, kind: &str, body: Value) {
    assert_eq!(json["kind"], kind);
    assert_eq!(json["body"], body);
}

async fn wait_for_hits(counter: &AtomicUsize, expected: usize) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while counter.load(Ordering::SeqCst) != expected {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("Event handler timeout");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn same_type_names_with_an_explicit_identity_keep_distinct_identities_and_wire_kinds() {
    FIRST_HITS.store(0, Ordering::SeqCst);
    SECOND_HITS.store(0, Ordering::SeqCst);
    assert_eq!(first::Same::IDENTITY, "integration::Same");
    assert_eq!(second::Same::IDENTITY, "integration.second.Same");
    assert_eq!(first::Same::KIND, "Same");
    assert_eq!(second::Same::KIND, "second.Same");

    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.ws("/socket", websocket);
        })
        .events(|events| {
            events.register::<first::Same>();
            events.register::<second::Same>();
        })
        .start()
        .await
        .expect("start");

    let app = running.app_ctx();
    app.emit(first::Same { first: 3 }).expect("emit first");
    wait_for_hits(&FIRST_HITS, 3).await;
    assert_eq!(SECOND_HITS.load(Ordering::SeqCst), 0);
    app.emit(second::Same { second: 4 }).expect("emit second");
    wait_for_hits(&SECOND_HITS, 4).await;
    assert_eq!(FIRST_HITS.load(Ordering::SeqCst), 3);

    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{}/socket", running.http))
        .await
        .expect("WebSocket connect");
    assert_wire(next_json(&mut socket).await, "Same", json!({ "first": 11 }));
    assert_wire(
        next_json(&mut socket).await,
        "second.Same",
        json!({ "second": 12 }),
    );

    app.push(Uid(Bytes::from_static(UID)), first::Same { first: 21 })
        .expect("push first");
    app.push(Uid(Bytes::from_static(UID)), second::Same { second: 22 })
        .expect("push second");
    assert_wire(next_json(&mut socket).await, "Same", json!({ "first": 21 }));
    assert_wire(
        next_json(&mut socket).await,
        "second.Same",
        json!({ "second": 22 }),
    );

    app.broadcast(TOPIC, first::Same { first: 31 })
        .expect("broadcast first");
    app.broadcast(TOPIC, second::Same { second: 32 })
        .expect("broadcast second");
    assert_wire(next_json(&mut socket).await, "Same", json!({ "first": 31 }));
    assert_wire(
        next_json(&mut socket).await,
        "second.Same",
        json!({ "second": 32 }),
    );

    socket.close(None).await.expect("WebSocket close");
    running.shutdown().await.expect("shutdown");
}
