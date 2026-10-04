pub(super) mod fly;
mod page;
mod ws;

use super::support::{runtime_config, text, IO_LIMIT};
use crate::load::{CallFuture, Client, OpenFuture, Outcome, Target};
use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LiveError, LivecellPlugin,
    RenderContext, PROTOCOL_VERSION,
};
use kxed::serde_json::{self, json, Value};
use kxed::App;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const PAGE_PATH: &str = "/counter";
const ENDPOINT: &str = "/_livecell";
const INCREMENT: &str = "increment";

struct Counter {
    count: u64,
}

impl LiveComponent for Counter {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if event.target != INCREMENT {
                return Err(LiveError::not_found("unknown event"));
            }
            self.count += 1;
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text(&counter_text(self.count))
    }
}

/// 值两侧带定界符，校验 `count=1.` 时不会被 `count=12.` 误中。
fn counter_text(count: u64) -> String {
    format!("count={count}.")
}

#[derive(Default)]
struct Stats {
    baseline_memory: AtomicU64,
    mounted_memory: AtomicU64,
    pages: AtomicU64,
    reply_bytes: AtomicU64,
    events: AtomicU64,
}

/// 每条客户端经真实 GET 挂载一个计数器 page 并建立 Livecell WebSocket；一次操作是一条 click event 往返，
/// 回执的 page root morph 必须带上自增后的值。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    if mode != "kxed" {
        return Err(format!("S16 has no mode {mode}"));
    }
    let plugin = LivecellPlugin::new()
        .page(PAGE_PATH, || Counter { count: 0 })
        .map_err(text)?;
    let running = App::new()
        .runtime_config(runtime_config(&[])?)
        .plugin(plugin)
        .start()
        .await
        .map_err(text)?;
    let addr = running.http_addr();
    let stats = Arc::new(Stats::default());
    let opener = stats.clone();
    let open = move || -> OpenFuture {
        let stats = opener.clone();
        Box::pin(async move {
            if stats.pages.load(Ordering::Relaxed) == 0 {
                let _ = stats.baseline_memory.compare_exchange(
                    0,
                    memory()?,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                );
            }
            let page = tokio::time::timeout(IO_LIMIT, Page::open(addr, stats.clone()))
                .await
                .map_err(|_| "page mount and connect timed out".to_string())??;
            stats.pages.fetch_add(1, Ordering::Relaxed);
            stats.mounted_memory.store(memory()?, Ordering::Relaxed);
            Ok(Box::new(page) as Box<dyn Client>)
        })
    };
    let stop = Box::pin(async move { running.shutdown().await.map_err(text) });
    Ok(Target::new(open, stop).with_extras(move || extras(&stats)))
}

/// 近似值：open 串行执行，首个 open 前到最后一个 open 后的进程内存差同时含服务端 page、WebSocket 连接与同进程客户端缓冲，
/// 并受分配器保留页影响，只作每 page 内存的量级上界。
fn extras(stats: &Stats) -> BTreeMap<String, f64> {
    let mut extras = BTreeMap::new();
    let events = stats.events.load(Ordering::Relaxed);
    if events > 0 {
        extras.insert(
            "morph_bytes_per_event".to_string(),
            stats.reply_bytes.load(Ordering::Relaxed) as f64 / events as f64,
        );
    }
    let pages = stats.pages.load(Ordering::Relaxed);
    if pages > 0 {
        let grown = stats
            .mounted_memory
            .load(Ordering::Relaxed)
            .saturating_sub(stats.baseline_memory.load(Ordering::Relaxed));
        extras.insert("page_memory_bytes".to_string(), grown as f64 / pages as f64);
    }
    extras
}

fn memory() -> Result<u64, String> {
    Ok(kxed_bench::process::usage()?.memory_bytes)
}

/// page 级 revision 要求同一时刻只有一条命令在途，`call` 串行执行正好满足。
struct Page {
    socket: ws::Socket,
    mounted: page::Mounted,
    revision: u64,
    count: u64,
    sequence: u64,
    stats: Arc<Stats>,
}

impl Page {
    async fn open(addr: SocketAddr, stats: Arc<Stats>) -> Result<Self, String> {
        let mounted = page::mount(addr, PAGE_PATH).await?;
        let socket = ws::Socket::connect(addr, ENDPOINT, mounted.cookie.as_deref()).await?;
        let mut page = Self {
            socket,
            mounted,
            revision: 0,
            count: 0,
            sequence: 0,
            stats,
        };
        let (ack, _) = page.exchange("connect", "connect", json!([])).await?;
        page.revision = revision(&ack)?;
        Ok(page)
    }

    /// 发送一条命令并等待回显同一 `event_id` 的回执；没有 `event_id` 的推送帧跳过，旧命令迟到的回执同样跳过。
    async fn exchange(
        &mut self,
        kind: &str,
        target: &str,
        calls: Value,
    ) -> Result<(Value, usize), String> {
        self.sequence += 1;
        let event_id = format!("{kind}-{}", self.sequence);
        let body = json!({
            "version": PROTOCOL_VERSION,
            "connection": self.mounted.connection,
            "page": self.mounted.page,
            "csrf": self.mounted.csrf,
            "revision": self.revision,
            "event_id": event_id,
            "kind": kind,
            "target": target,
            "payload": {},
            "updates": [],
            "calls": calls,
        })
        .to_string();
        self.socket.send_text(body.as_bytes()).await?;
        loop {
            let frame = self.socket.recv_text().await?;
            let reply: Value =
                serde_json::from_str(&frame).map_err(|error| format!("{kind} reply: {error}"))?;
            if reply["$kxed"] == "chunk" {
                return Err(format!("{kind} reply was split into chunk frames"));
            }
            if reply["event_id"].as_str() != Some(event_id.as_str()) {
                continue;
            }
            if !reply["error"].is_null() {
                return Err(format!("{kind} failed: {}", reply["error"]));
            }
            return Ok((reply, frame.len()));
        }
    }
}

impl Client for Page {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            let calls = json!([{ "method": INCREMENT, "params": [], "metadata": {} }]);
            let (reply, bytes) =
                tokio::time::timeout(IO_LIMIT, self.exchange("event", INCREMENT, calls))
                    .await
                    .map_err(|_| "event round-trip timed out".to_string())??;
            self.revision = revision(&reply)?;
            let expected = counter_text(self.count + 1);
            let morphed = reply["effects"].as_array().is_some_and(|effects| {
                effects.iter().any(|effect| {
                    effect["kind"] == "morph"
                        && effect["html"]
                            .as_str()
                            .is_some_and(|html| html.contains(&expected))
                })
            });
            if !morphed {
                return Err(format!(
                    "event reply omitted a morph with {expected}: {reply}"
                ));
            }
            self.count += 1;
            self.stats
                .reply_bytes
                .fetch_add(bytes as u64, Ordering::Relaxed);
            self.stats.events.fetch_add(1, Ordering::Relaxed);
            Ok(Outcome::Accepted)
        })
    }
}

fn revision(reply: &Value) -> Result<u64, String> {
    reply["revision"]
        .as_u64()
        .ok_or_else(|| "reply omitted revision".to_owned())
}
