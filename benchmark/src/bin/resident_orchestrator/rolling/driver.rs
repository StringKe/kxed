//! R12 的持续负载：每个 key 一个顺序调用者，轮流打到当前在册的进程上，逐 key 的账本判定计数连续与 fence 单调。
//! 调用只发给在册进程，因此连不上、应答丢失、409 与其他状态码都是失败；503 可重试，504 与 502 记为结果未知。

use crate::http::{self, Outcome};
use crate::ledger::Ledger;
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;

const PACE: Duration = Duration::from_millis(20);

#[derive(Debug, Default)]
pub(super) struct KeyReport {
    pub ok: u64,
    pub unavailable: u64,
    pub unknown: u64,
    pub executors: BTreeSet<u32>,
}

struct KeyState {
    name: String,
    completed: AtomicU64,
    ok: AtomicU64,
    owner: AtomicU32,
}

/// 控制方与调用者共享：在册地址、停止信号、第一个失败与逐 key 进度。
pub(super) struct Load {
    targets: Mutex<Vec<SocketAddr>>,
    stop: AtomicBool,
    failure: Mutex<Option<String>>,
    keys: Vec<KeyState>,
}

pub(super) type Caller = JoinHandle<(Ledger, KeyReport)>;

impl Load {
    pub fn new(keys: &[String], targets: Vec<SocketAddr>) -> Arc<Self> {
        Arc::new(Self {
            targets: Mutex::new(targets),
            stop: AtomicBool::new(false),
            failure: Mutex::new(None),
            keys: keys
                .iter()
                .map(|name| KeyState {
                    name: name.clone(),
                    completed: AtomicU64::new(0),
                    ok: AtomicU64::new(0),
                    owner: AtomicU32::new(0),
                })
                .collect(),
        })
    }

    pub fn spawn(self: &Arc<Self>) -> Vec<Caller> {
        (0..self.keys.len())
            .map(|index| tokio::spawn(drive(self.clone(), index)))
            .collect()
    }

    pub fn retire(&self, addr: SocketAddr) {
        self.targets
            .lock()
            .unwrap()
            .retain(|target| *target != addr);
    }

    pub fn enlist(&self, addr: SocketAddr) {
        self.targets.lock().unwrap().push(addr);
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    pub fn failure(&self) -> Result<(), String> {
        match self.failure.lock().unwrap().clone() {
            Some(failure) => Err(failure),
            None => Ok(()),
        }
    }

    /// 最近一次成功应答的执行者 pid；还没有成功应答时为 0。
    pub fn owners(&self) -> Vec<u32> {
        self.keys
            .iter()
            .map(|key| key.owner.load(Ordering::Acquire))
            .collect()
    }

    /// 每个调用者都再完成一次调用：退役前选中的地址只可能出现在这之前的那一次在途调用里。
    pub async fn settle_in_flight(&self, phase: &str) -> Result<(), String> {
        let base = self.counts(|key| &key.completed);
        self.wait(phase, "finish the call in flight", |load| {
            load.counts(|key| &key.completed)
                .iter()
                .zip(&base)
                .all(|(now, then)| now > then)
        })
        .await
    }

    /// 每个 key 都在 `limit` 内再拿到至少一次成功应答，证明集群在这一步之后仍在服务全部 key。
    pub async fn progress(&self, phase: &str, limit: Duration) -> Result<(), String> {
        let base = self.counts(|key| &key.ok);
        let started = Instant::now();
        loop {
            self.failure()?;
            let now = self.counts(|key| &key.ok);
            if now.iter().zip(&base).all(|(now, then)| now > then) {
                return Ok(());
            }
            if started.elapsed() >= limit {
                let stalled: Vec<&str> = self
                    .keys
                    .iter()
                    .zip(now.iter().zip(&base))
                    .filter(|(_, (now, then))| now <= then)
                    .map(|(key, _)| key.name.as_str())
                    .collect();
                return Err(format!(
                    "{phase}: keys {stalled:?} got no reply within {limit:?}"
                ));
            }
            tokio::time::sleep(PACE).await;
        }
    }

    fn counts(&self, field: impl Fn(&KeyState) -> &AtomicU64) -> Vec<u64> {
        self.keys
            .iter()
            .map(|key| field(key).load(Ordering::Acquire))
            .collect()
    }

    async fn wait(
        &self,
        phase: &str,
        what: &str,
        done: impl Fn(&Self) -> bool,
    ) -> Result<(), String> {
        let started = Instant::now();
        while !done(self) {
            self.failure()?;
            if started.elapsed() >= Duration::from_secs(15) {
                return Err(format!("{phase}: callers did not {what}"));
            }
            tokio::time::sleep(PACE).await;
        }
        Ok(())
    }

    fn fail(&self, failure: String) {
        self.failure.lock().unwrap().get_or_insert(failure);
        self.stop();
    }
}

async fn drive(load: Arc<Load>, index: usize) -> (Ledger, KeyReport) {
    let key = &load.keys[index];
    let mut ledger = Ledger::new();
    let mut report = KeyReport::default();
    let mut turn = 0usize;
    while !load.stop.load(Ordering::Acquire) {
        let target = {
            let targets = load.targets.lock().unwrap();
            targets[(turn + index) % targets.len()]
        };
        turn += 1;
        let outcome = http::increment(target, &key.name).await;
        let verdict = match outcome {
            Outcome::Reply(reply) => ledger.record("R12", reply).map(|()| {
                report.ok += 1;
                report.executors.insert(reply.pid);
                key.owner.store(reply.pid, Ordering::Release);
                key.ok.fetch_add(1, Ordering::AcqRel);
            }),
            Outcome::Status(503) => {
                report.unavailable += 1;
                Ok(())
            }
            Outcome::Status(502 | 504) => {
                ledger.unknown();
                report.unknown += 1;
                Ok(())
            }
            other => Err(format!("{target} answered {other:?}")),
        };
        key.completed.fetch_add(1, Ordering::AcqRel);
        if let Err(error) = verdict {
            load.fail(format!("R12 key {}: {error}", key.name));
            break;
        }
        tokio::time::sleep(PACE).await;
    }
    (ledger, report)
}
