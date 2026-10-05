use super::client;
use super::owner::{self, Owner};
use crate::run::{saturate_then, LoadFuture, Outcome, Overflow, Plan, Report};
use futures_util::{SinkExt, StreamExt};
use kxed::plugins::livecell::LivecellPlugin;
use kxed::serde_json::{json, Value};
use kxed::{App, ConfigLoader, Running, RuntimeConfig};
use kxed_fabric::{Dest, FabricHandle, NodeId, Reject, KIND_PLUGIN_SESSION};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

/// 每条消息 24 个 48KiB 分块约 1.1MiB，30 条即越过 32MiB，字节上限先于 32 条的排队上限触发。
const CHUNKS: usize = 24;
const CHUNK_BYTES: usize = 48 * 1024;
const DROPPED: &str = "kxed_livecell_push_dropped_total{reason=\"channel\"} ";

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

fn config(seed: &str) -> Result<RuntimeConfig, String> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in [
        ("tasks.storage.url", json!("sqlite::memory:")),
        ("tasks.storage.allow_process_local_in_cluster", json!(true)),
        ("fabric.cluster.bind", json!("127.0.0.1:0")),
        ("fabric.gossip.bind", json!("127.0.0.1:0")),
        ("server.http.bind", json!("127.0.0.1:0")),
        ("server.tcp.bind", json!("127.0.0.1:0")),
        ("server.udp.bind", json!("127.0.0.1:0")),
        ("fabric.seeds", json!([seed])),
        ("fabric.placement.quorum", json!(2)),
    ] {
        loader = loader
            .with_override(path, value)
            .map_err(|error| error.to_string())?;
    }
    let repository = loader.load().map_err(|error| error.to_string())?;
    RuntimeConfig::from_repository(repository).map_err(|error| error.to_string())
}

async fn converge(peer: &FabricHandle, running: &Running) -> Result<NodeId, String> {
    let app = running
        .state::<FabricHandle>()
        .ok_or("the access node has no fabric handle")?;
    for _ in 0..600 {
        let ready = |handle: &FabricHandle| {
            handle.live_nodes().len() == 2 && handle.placement_agreement().holds()
        };
        if ready(peer) && ready(&app) {
            return Ok(app.local_id());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err("the access node and the owner never converged".into())
}

/// 经接入节点打开一条代理到 owner 的 WebSocket，握手完成后返回它与回推通道号、epoch。
async fn attach(
    addr: SocketAddr,
    page: &str,
    owner: &Owner,
) -> Result<(Socket, u64, Value), String> {
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/_livecell"))
        .await
        .map_err(|error| format!("WebSocket upgrade: {error}"))?;
    let connect = json!({
        "version": 1, "connection": "conn-proxy", "page": page, "csrf": "csrf-proxy", "revision": 0,
        "event_id": "connect", "kind": "connect", "target": "connect", "payload": {}, "updates": [], "calls": [],
    });
    socket
        .send(Message::Text(connect.to_string().into()))
        .await
        .map_err(|error| format!("send connect: {error}"))?;
    tokio::time::timeout(Duration::from_secs(10), socket.next())
        .await
        .map_err(|_| "proxied handshake timed out".to_string())?
        .ok_or("socket closed before the handshake")?
        .map_err(|error| format!("handshake frame: {error}"))?;
    let (channel, epoch) = owner.attachment().ok_or("owner never saw the connect")?;
    Ok((socket, channel, epoch))
}

struct Pusher {
    peer: FabricHandle,
    app: NodeId,
    turn: AtomicU64,
}

impl Pusher {
    /// 某一块被 Fabric 回压拒绝时与 owner 推送泵相同：整条放弃、不发剩余分块，返回 false。
    fn push(&self, channel: u64, epoch: &Value, chunks: usize) -> Result<bool, String> {
        let id = self.turn.fetch_add(1, Ordering::Relaxed).to_string();
        let header = json!({
            "version": 6, "epoch": epoch, "op": "Message", "channel": channel,
            "subject": null, "tenant": null, "auth_session": null,
        })
        .to_string();
        let data = "A".repeat(CHUNK_BYTES);
        for index in 0..chunks {
            let frame = json!({
                "$kxed": "chunk", "id": id, "index": index, "total": chunks, "encoding": "base64", "data": data,
            });
            match self.peer.tell_segmented(
                Dest::Node(self.app),
                KIND_PLUGIN_SESSION,
                bytes::Bytes::from(header.clone()),
                bytes::Bytes::from(frame.to_string()),
            ) {
                Ok(()) => {}
                Err(Reject::Busy) => return Ok(false),
                Err(error) => return Err(format!("owner push tell: {error:?}")),
            }
        }
        Ok(true)
    }
}

async fn dropped(addr: SocketAddr) -> Result<u64, String> {
    let response = client::get(addr, "/metrics", None, None).await?;
    response
        .body
        .lines()
        .find_map(|line| line.strip_prefix(DROPPED))
        .and_then(|value| value.trim().parse().ok())
        .ok_or_else(|| "metrics omitted the channel push drops".to_string())
}

/// 接入节点上一条代理连接的浏览器不读 socket，owner 持续回推分块消息：回推通道到 32MiB 后整条丢弃并计数，
/// 撤负载后关闭这条连接，新连接上的一条回推必须原样送达。
pub(in crate::drivers) async fn forwarded_push(window: Duration) -> Result<Report, String> {
    let owner = Arc::new(Owner::default());
    let peer = owner::boot(owner.clone()).await?;
    let seed = peer
        .gossip_advertise()
        .ok_or("owner has no gossip address")?
        .to_string();
    let running = App::new()
        .runtime_config(config(&seed)?)
        .http_bind(([127, 0, 0, 1], 0).into())
        .plugin(LivecellPlugin::new())
        .start()
        .await
        .map_err(|error| error.to_string())?;
    let addr = running.http_addr();
    let app = converge(&peer, &running).await?;
    let tag: String = kxed_fabric::placement::pinned_tag(peer.local_id(), peer.local_generation())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let page = format!("{tag}0123456789abcdef0123456789abcdef");
    let (stalled, channel, epoch) = attach(addr, &page, &owner).await?;
    let stalled = Arc::new(Mutex::new(Some(stalled)));
    let pusher = Arc::new(Pusher {
        peer,
        app,
        turn: AtomicU64::new(0),
    });
    let baseline = dropped(addr).await?;
    let seen = Arc::new(AtomicU64::new(baseline));
    let load = {
        let (pusher, seen, epoch) = (pusher.clone(), seen.clone(), epoch.clone());
        move || -> LoadFuture {
            let (pusher, seen, epoch) = (pusher.clone(), seen.clone(), epoch.clone());
            Box::pin(async move {
                if !pusher.push(channel, &epoch, CHUNKS)? {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    return Ok(Outcome::Rejected);
                }
                let now = dropped(addr).await?;
                if seen.fetch_max(now, Ordering::Relaxed) < now {
                    Ok(Outcome::Rejected)
                } else {
                    Ok(Outcome::Accepted)
                }
            })
        }
    };
    let release = {
        let stalled = stalled.clone();
        move || {
            drop(
                stalled
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .take(),
            )
        }
    };
    let probe = {
        let (pusher, owner) = (pusher.clone(), owner.clone());
        async move {
            if dropped(addr).await? == baseline {
                return Err("the access-node push channel never dropped a message".into());
            }
            let (mut socket, channel, epoch) = attach(addr, &page, &owner).await?;
            if !pusher.push(channel, &epoch, 1)? {
                return Err("the recovered owner push was refused".into());
            }
            let frame = tokio::time::timeout(Duration::from_secs(5), socket.next())
                .await
                .map_err(|_| "a fresh proxied socket received no push".to_string())?
                .ok_or("the fresh socket closed")?
                .map_err(|error| format!("fresh socket: {error}"))?;
            match frame {
                Message::Text(text) if text.contains("\"chunk\"") => Ok(()),
                other => Err(format!("unexpected recovered frame {other:?}")),
            }
        }
    };
    let plan = Plan {
        concurrency: 4,
        p99_limit: Duration::from_millis(100),
        overflow: Overflow::Rejects,
    };
    let report = saturate_then(window, plan, load, release, probe).await;
    let shutdown = running.shutdown().await.map_err(|error| error.to_string());
    let report = report?;
    shutdown.map(|()| report)
}
