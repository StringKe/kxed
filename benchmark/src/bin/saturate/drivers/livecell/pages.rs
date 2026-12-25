use super::client;
use crate::run::Outcome;
use kxed::plugins::livecell::PROTOCOL_VERSION;
use kxed::serde_json::{self, Value, json};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub(super) const PAGE_PATH: &str = "/tick";
pub(super) const TICK: &str = "tick";
const ENDPOINT: &str = "/_livecell";
/// 全局 `max_pages` 已满时 mount 回包的错误文案，与首屏准入闸的 503 区分。
const PAGE_CAPACITY: &str = "the livecell page capacity is exhausted";

/// 客户端持有的一个在线 page；命令按 page revision 串行，所以同一时刻只让一个负载循环拿着它。
struct Held {
    page: String,
    connection: String,
    csrf: String,
    revision: u64,
    cookie: Option<String>,
}

impl Held {
    fn parse(html: &str, cookie: Option<String>) -> Result<Self, String> {
        Ok(Self {
            page: client::attribute(html, "data-livecell-page")?,
            connection: client::attribute(html, "data-livecell-connection")?,
            csrf: client::attribute(html, "data-livecell-csrf")?,
            revision: 0,
            cookie,
        })
    }

    fn command(&self, kind: &str, target: &str, calls: Value, event_id: String) -> String {
        json!({
            "version": PROTOCOL_VERSION,
            "connection": self.connection,
            "page": self.page,
            "csrf": self.csrf,
            "revision": self.revision,
            "event_id": event_id,
            "kind": kind,
            "target": target,
            "payload": {},
            "updates": [],
            "calls": calls,
        })
        .to_string()
    }
}

/// 在线 page 集合的客户端视图，条数由服务端 `max_pages` 封顶。
pub(super) struct Pages {
    addr: SocketAddr,
    held: Mutex<VecDeque<Held>>,
    newest_cookie: Mutex<Option<String>>,
    events: AtomicU64,
    sources: AtomicU64,
}

impl Pages {
    pub fn new(addr: SocketAddr) -> Arc<Self> {
        Arc::new(Self {
            addr,
            held: Mutex::new(VecDeque::new()),
            newest_cookie: Mutex::new(None),
            events: AtomicU64::new(0),
            sources: AtomicU64::new(0),
        })
    }

    /// 八拍一轮：新 session mount 三拍、复用最新 session mount 一拍，事件、导航各一到两拍，drop 一拍。
    /// mount 的净增长快于 drop，全局 page 表很快顶满并持续拒绝；drop 与导航让每秒都有 page 退役与重建。
    pub async fn step(&self, turn: u64) -> Result<Outcome, String> {
        match turn % 8 {
            0..=2 => self.mount(false).await,
            3 => self.mount(true).await,
            4 | 7 => self.event().await,
            5 => self.navigate().await,
            _ => self.drop_oldest().await,
        }
    }

    async fn mount(&self, reuse_session: bool) -> Result<Outcome, String> {
        let cookie = if reuse_session {
            lock(&self.newest_cookie).clone()
        } else {
            None
        };
        let source = self.source();
        let response = client::get(self.addr, PAGE_PATH, cookie.as_deref(), Some(&source)).await?;
        match response.status {
            200 => {
                let held = Held::parse(&response.body, response.cookie.or(cookie))?;
                lock(&self.newest_cookie).clone_from(&held.cookie);
                lock(&self.held).push_back(held);
                Ok(Outcome::Accepted)
            }
            // 只有 page 预算的拒绝算有界拒绝：首屏准入闸的 429 与 503 记为错误，驱动随之 FAIL。
            503 if response.body.contains(PAGE_CAPACITY) => Ok(Outcome::Rejected),
            413 => Ok(Outcome::Rejected),
            status => Err(format!("mount returned HTTP {status}: {}", response.body)),
        }
    }

    async fn event(&self) -> Result<Outcome, String> {
        let Some(mut held) = self.take() else {
            return self.mount(false).await;
        };
        let calls = json!([{ "method": TICK, "params": [], "metadata": {} }]);
        let reply = self
            .send(&held.command("event", TICK, calls, self.event_id()))
            .await?;
        held.revision = revision(&reply)?;
        lock(&self.held).push_back(held);
        Ok(Outcome::Accepted)
    }

    /// 站内导航在同一 session 内替换 page，替换享有容量豁免，前序 page 的结果进入 retired 回放环。
    async fn navigate(&self) -> Result<Outcome, String> {
        let Some(held) = self.take() else {
            return self.mount(false).await;
        };
        let reply = self
            .send(&held.command("navigate", PAGE_PATH, json!([]), self.event_id()))
            .await?;
        let field = |name: &str| {
            reply[name]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("navigate reply omitted {name}"))
        };
        let replaced = Held {
            page: field("page")?,
            connection: field("connection")?,
            csrf: field("csrf")?,
            revision: revision(&reply)?,
            cookie: held.cookie,
        };
        lock(&self.held).push_back(replaced);
        Ok(Outcome::Accepted)
    }

    async fn drop_oldest(&self) -> Result<Outcome, String> {
        let Some(held) = self.take() else {
            return self.mount(false).await;
        };
        self.drop_page(held).await.map(|()| Outcome::Accepted)
    }

    async fn drop_page(&self, held: Held) -> Result<(), String> {
        self.send(&held.command("drop", "drop", json!([]), self.event_id()))
            .await
            .map(drop)
    }

    /// 撤负载后客户端全部离开，再从空表 mount 一个新 page 并完成一次事件往返。
    pub async fn probe(&self) -> Result<(), String> {
        while let Some(held) = self.take() {
            self.drop_page(held).await?;
        }
        match self.mount(false).await? {
            Outcome::Accepted => {}
            Outcome::Rejected => {
                return Err("mount still rejected after every page was dropped".into());
            }
        }
        let held = self
            .take()
            .ok_or("probe page missing from the client view")?;
        let calls = json!([{ "method": TICK, "params": [], "metadata": {} }]);
        let reply = self
            .send(&held.command("event", TICK, calls, self.event_id()))
            .await?;
        if revision(&reply)? != held.revision + 1 {
            return Err(format!(
                "probe event returned revision {}",
                reply["revision"]
            ));
        }
        self.drop_page(Held {
            revision: held.revision + 1,
            ..held
        })
        .await
    }

    async fn send(&self, body: &str) -> Result<Value, String> {
        let source = self.source();
        let response = client::post(self.addr, ENDPOINT, body, Some(&source)).await?;
        if response.status != 200 {
            return Err(format!(
                "command returned HTTP {}: {}",
                response.status, response.body
            ));
        }
        let reply: Value = serde_json::from_str(&response.body)
            .map_err(|error| format!("command reply: {error}"))?;
        if !reply["error"].is_null() {
            return Err(format!("command failed: {}", reply["error"]));
        }
        Ok(reply)
    }

    fn take(&self) -> Option<Held> {
        lock(&self.held).pop_front()
    }

    fn event_id(&self) -> String {
        format!("sat-{}", self.events.fetch_add(1, Ordering::Relaxed))
    }

    /// 每个请求换一个 10.0.0.0/8 内的来源地址，模拟大量浏览器经可信代理到达。
    fn source(&self) -> String {
        let n = self.sources.fetch_add(1, Ordering::Relaxed);
        format!("10.{}.{}.{}", (n >> 16) & 0xff, (n >> 8) & 0xff, n & 0xff)
    }
}

fn revision(reply: &Value) -> Result<u64, String> {
    reply["revision"]
        .as_u64()
        .ok_or_else(|| "command reply omitted revision".to_owned())
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}
