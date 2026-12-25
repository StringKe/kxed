//! 模拟负载均衡：每秒探测一次各进程的 `/readyz`，只把新请求与新连接发给最近一次探测为 200 的进程。
//! 摘除传播的延迟因此是真实存在的，进程自己不摘流时这段时间里的请求会落到正在停机的进程上。

use crate::http::{self, Outcome};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::JoinHandle;

pub(super) const PROBE_INTERVAL: Duration = Duration::from_secs(1);
const PACE: Duration = Duration::from_millis(10);
const FAST_MILLIS: u64 = 5;
const SLOW_MILLIS: u64 = 2_000;

#[derive(Clone, Copy)]
pub(super) struct Member {
    pub http: SocketAddr,
    pub ops: SocketAddr,
}

#[derive(Default)]
pub(super) struct HttpCounts {
    pub ok: AtomicU64,
    pub unavailable: AtomicU64,
    pub other: AtomicU64,
    pub unreachable: AtomicU64,
    pub lost: AtomicU64,
}

pub(super) struct Pool {
    members: Mutex<Vec<Member>>,
    ready: Mutex<Vec<SocketAddr>>,
    pub stop: AtomicBool,
    pub http: HttpCounts,
}

impl Pool {
    pub fn new(members: Vec<Member>) -> Arc<Self> {
        let ready = members.iter().map(|member| member.http).collect();
        Arc::new(Self {
            members: Mutex::new(members),
            ready: Mutex::new(ready),
            stop: AtomicBool::new(false),
            http: HttpCounts::default(),
        })
    }

    pub fn replace(&self, slot: usize, member: Member) {
        self.members.lock().unwrap()[slot] = member;
    }

    /// 第 `turn` 次选取的目标；没有 ready 进程时为 `None`。
    pub fn pick(&self, turn: usize) -> Option<SocketAddr> {
        let ready = self.ready.lock().unwrap();
        (!ready.is_empty()).then(|| ready[turn % ready.len()])
    }

    pub fn contains(&self, addr: SocketAddr) -> bool {
        self.ready.lock().unwrap().contains(&addr)
    }

    pub fn spawn_prober(self: &Arc<Self>) -> JoinHandle<()> {
        let pool = self.clone();
        tokio::spawn(async move {
            while !pool.stop.load(Ordering::Acquire) {
                let members = pool.members.lock().unwrap().clone();
                let mut ready = Vec::with_capacity(members.len());
                for member in members {
                    if http::ready(member.ops).await {
                        ready.push(member.http);
                    }
                }
                *pool.ready.lock().unwrap() = ready;
                tokio::time::sleep(PROBE_INTERVAL).await;
            }
        })
    }

    /// `fast` 个短请求调用者与 `slow` 个 2s 慢请求调用者。
    pub fn spawn_http(self: &Arc<Self>, fast: usize, slow: usize) -> Vec<JoinHandle<()>> {
        (0..fast + slow)
            .map(|index| {
                let millis = if index < fast {
                    FAST_MILLIS
                } else {
                    SLOW_MILLIS
                };
                tokio::spawn(drive(self.clone(), index, millis))
            })
            .collect()
    }

    pub fn http_line(&self) -> String {
        let counts = &self.http;
        let ok = counts.ok.load(Ordering::Acquire);
        let failed = [
            &counts.unavailable,
            &counts.other,
            &counts.unreachable,
            &counts.lost,
        ]
        .iter()
        .map(|count| count.load(Ordering::Acquire))
        .sum::<u64>();
        let total = ok + failed;
        format!(
            "http_total={total} http_ok={ok} http_503={} http_other={} http_unreachable={} http_lost={} http_non_2xx_ratio={:.6}",
            counts.unavailable.load(Ordering::Acquire),
            counts.other.load(Ordering::Acquire),
            counts.unreachable.load(Ordering::Acquire),
            counts.lost.load(Ordering::Acquire),
            if total == 0 {
                0.0
            } else {
                failed as f64 / total as f64
            },
        )
    }

    /// 探测间隔 1s 远短于 5s 摘流延迟：负载端在进程停止接纳前就已换目标，任何非 2xx 都是摘流失效。
    pub fn verdict(&self) -> Result<(), String> {
        let counts = &self.http;
        let failed = [
            &counts.unavailable,
            &counts.other,
            &counts.unreachable,
            &counts.lost,
        ]
        .iter()
        .map(|count| count.load(Ordering::Acquire))
        .sum::<u64>();
        if failed > 0 || counts.ok.load(Ordering::Acquire) == 0 {
            return Err(format!(
                "R14: HTTP calls failed during the rolling restart: {}",
                self.http_line()
            ));
        }
        Ok(())
    }
}

async fn drive(pool: Arc<Pool>, index: usize, millis: u64) {
    let mut turn = index;
    while !pool.stop.load(Ordering::Acquire) {
        turn += 1;
        let Some(target) = pool.pick(turn) else {
            tokio::time::sleep(PACE).await;
            continue;
        };
        let counts = &pool.http;
        let counter = match http::slow(target, millis).await {
            Outcome::Status(200) | Outcome::Reply(_) => &counts.ok,
            Outcome::Status(503) => &counts.unavailable,
            Outcome::Status(_) => &counts.other,
            Outcome::Unreachable => &counts.unreachable,
            Outcome::Lost => &counts.lost,
        };
        counter.fetch_add(1, Ordering::AcqRel);
        tokio::time::sleep(PACE).await;
    }
}
