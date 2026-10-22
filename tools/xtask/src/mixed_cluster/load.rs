use super::audit::{self, Emissions, Emitted};
use crate::rooms_cluster::client::Client;
use crate::support::idempotent::{classify, Keys, Submitted, Unconfirmed};
use anyhow::Result;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// 负载线程只投递到这里列出的 HTTP 端口；冻结或杀掉进程之前先把它移出，恢复后再加回。
#[derive(Clone, Default)]
pub struct Serving(Arc<RwLock<Vec<u16>>>);

impl Serving {
    pub fn set(&self, ports: Vec<u16>) {
        *self.0.write().expect("serving lock") = ports;
    }

    fn pick(&self, turn: usize) -> Option<u16> {
        let ports = self.0.read().expect("serving lock");
        (!ports.is_empty()).then(|| ports[turn % ports.len()])
    }
}

#[derive(Default)]
pub struct Stats {
    ok: AtomicU64,
    unavailable: AtomicU64,
    offline: AtomicU64,
    unconfirmed: AtomicU64,
    slowest_ms: AtomicU64,
    unexpected: Mutex<Vec<String>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub ok: u64,
    pub unavailable: u64,
    pub offline: u64,
    pub unconfirmed: u64,
    pub slowest_ms: u64,
}

impl Stats {
    pub fn counts(&self) -> Counts {
        Counts {
            ok: self.ok.load(Ordering::Relaxed),
            unavailable: self.unavailable.load(Ordering::Relaxed),
            offline: self.offline.load(Ordering::Relaxed),
            unconfirmed: self.unconfirmed.load(Ordering::Relaxed),
            slowest_ms: self.slowest_ms.swap(0, Ordering::Relaxed),
        }
    }

    pub fn unexpected(&self) -> Vec<String> {
        self.unexpected.lock().expect("stats lock").clone()
    }

    /// 200 计成功；503、连接失败与 Task 提交确认未知的 504 是故障窗口内允许的「暂不可用」；发射的 504 计为确认未知；
    /// `ctx.push` 返回 `Ok(false)` 时 `/push/{uid}` 回 404 `no_route`，计为离线；候选被冻结时 504
    /// `push_unconfirmed` 计为确认未知（`PushError::Unconfirmed`）；其余状态都是缺陷线索。
    fn record(
        &self,
        label: &str,
        port: u16,
        started: Instant,
        outcome: anyhow::Result<(u16, Vec<u8>)>,
    ) -> Option<Vec<u8>> {
        let elapsed = started.elapsed().as_millis() as u64;
        self.slowest_ms.fetch_max(elapsed, Ordering::Relaxed);
        match outcome {
            Ok((200, body)) => {
                self.ok.fetch_add(1, Ordering::Relaxed);
                Some(body)
            }
            Ok((503, _)) | Err(_) => {
                self.unavailable.fetch_add(1, Ordering::Relaxed);
                None
            }
            Ok((504, body)) if label == "task submit" && candidate(&body).is_some() => {
                self.unavailable.fetch_add(1, Ordering::Relaxed);
                None
            }
            Ok((404, body)) if label == "push" && is_no_route(&body) => {
                self.offline.fetch_add(1, Ordering::Relaxed);
                None
            }
            Ok((504, body)) if label == "push" && has_code(&body, "push_unconfirmed") => {
                self.unconfirmed.fetch_add(1, Ordering::Relaxed);
                None
            }
            Ok((504, body)) if label == "audit emit" && audit::is_unconfirmed(&body) => {
                self.unconfirmed.fetch_add(1, Ordering::Relaxed);
                None
            }
            Ok((status, body)) => {
                let mut unexpected = self.unexpected.lock().expect("stats lock");
                if unexpected.len() < 8 {
                    unexpected.push(format!(
                        "{label} on {port} returned {status} after {elapsed}ms: {}",
                        String::from_utf8_lossy(&body)
                    ));
                }
                None
            }
        }
    }
}

/// 已被接纳的持久 Task：提交返回 200 就必须在共享库里走到 succeeded。
/// 返回 504 的提交另记键与候选 id，收敛后按原键重提对账。
#[derive(Default)]
pub struct Accepted {
    ids: Mutex<Vec<String>>,
    unconfirmed: Mutex<Vec<Unconfirmed>>,
}

impl Accepted {
    pub fn drain(&self) -> Vec<String> {
        std::mem::take(&mut *self.ids.lock().expect("accepted lock"))
    }

    pub fn drain_unconfirmed(&self) -> Vec<Unconfirmed> {
        std::mem::take(&mut *self.unconfirmed.lock().expect("accepted lock"))
    }
}

pub struct Load {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    pub tasks: Arc<Stats>,
    pub audit: Arc<Stats>,
    pub push: Arc<Stats>,
    pub accepted: Arc<Accepted>,
    pub emissions: Arc<Emissions>,
}

const PAUSE: Duration = Duration::from_millis(20);
/// 每次发射都要在检查点逐条对账，间隔放宽让单次检查有界。
const AUDIT_PAUSE: Duration = Duration::from_millis(100);

impl Load {
    /// 每类负载两个线程，按轮转挑选存活进程：持久 Task 提交、Event 发射、跨进程 push 与 Topic 广播。
    /// 每次 Task 提交与 Event 发射带本轮唯一的 `Idempotency-Key`，发射的 action 就是这个键。
    pub fn start(operator: &str, serving: &Serving, push_uids: Vec<String>) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let tasks = Arc::new(Stats::default());
        let audit = Arc::new(Stats::default());
        let push = Arc::new(Stats::default());
        let accepted = Arc::new(Accepted::default());
        let emissions = Arc::new(Emissions::default());
        let keys = Arc::new(Keys::new("mixed-cluster")?);
        let audit_keys = Arc::new(Keys::new("mixed-audit")?);
        let mut threads = Vec::new();
        for lane in 0..2 {
            let context = Lane {
                client: Client::new(operator),
                serving: serving.clone(),
                stop: stop.clone(),
                lane,
            };
            let (stats, accepted, keys) = (tasks.clone(), accepted.clone(), keys.clone());
            threads.push(context.clone_lane().spawn(PAUSE, move |lane, port, turn| {
                let path = format!("/tasks/sleep?ms={}", 20 + turn % 60);
                let key = keys.next();
                let started = Instant::now();
                let outcome = lane
                    .client
                    .request_keyed(port, "POST", &path, &key)
                    .map(|response| (response.status, response.body));
                if let Ok((504, body)) = &outcome {
                    if let Some(candidate) = candidate(body) {
                        let entry = Unconfirmed {
                            key,
                            path,
                            candidate,
                        };
                        accepted
                            .unconfirmed
                            .lock()
                            .expect("accepted lock")
                            .push(entry);
                    }
                }
                if let Some(body) = stats.record("task submit", port, started, outcome) {
                    if let Some(id) = task_id(&body) {
                        accepted.ids.lock().expect("accepted lock").push(id);
                    }
                }
            }));
            let (stats, emissions, keys) = (audit.clone(), emissions.clone(), audit_keys.clone());
            threads.push(
                context
                    .clone_lane()
                    .spawn(AUDIT_PAUSE, move |lane, port, _| {
                        if !emissions.begin() {
                            return;
                        }
                        let key = keys.next();
                        let started = Instant::now();
                        let outcome = lane
                            .client
                            .post_json_keyed(port, "/audit", &key, audit::body(&key).as_bytes())
                            .map(|response| (response.status, response.body));
                        let emitted = audit::classify(&outcome).map(|outcome| Emitted {
                            action: key.clone(),
                            key,
                            outcome,
                        });
                        stats.record("audit emit", port, started, outcome);
                        emissions.finish(emitted);
                    }),
            );
            let (stats, uids) = (push.clone(), push_uids.clone());
            threads.push(context.clone_lane().spawn(PAUSE, move |lane, port, turn| {
                let body = format!(r#"{{"text":"mixed-{turn}"}}"#);
                let path = if turn % 2 == 0 && !uids.is_empty() {
                    format!("/push/{}", uids[turn / 2 % uids.len()])
                } else {
                    "/broadcast/lobby".to_owned()
                };
                let started = Instant::now();
                let outcome = lane.call(port, "POST", &path, Some(body.as_bytes()));
                stats.record("push", port, started, outcome);
            }));
        }
        Ok(Self {
            stop,
            threads,
            tasks,
            audit,
            push,
            accepted,
            emissions,
        })
    }

    pub fn unexpected(&self) -> Vec<String> {
        [&self.tasks, &self.audit, &self.push]
            .iter()
            .flat_map(|stats| stats.unexpected())
            .collect()
    }

    pub fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        for thread in self.threads {
            let _ = thread.join();
        }
    }
}

struct Lane {
    client: Client,
    serving: Serving,
    stop: Arc<AtomicBool>,
    lane: usize,
}

impl Lane {
    fn clone_lane(&self) -> Self {
        Self {
            client: self.client.clone(),
            serving: self.serving.clone(),
            stop: self.stop.clone(),
            lane: self.lane,
        }
    }

    fn call(
        &self,
        port: u16,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
    ) -> anyhow::Result<(u16, Vec<u8>)> {
        self.client
            .request(port, method, path, body)
            .map(|response| (response.status, response.body))
    }

    fn spawn(
        self,
        pause: Duration,
        step: impl Fn(&Lane, u16, usize) + Send + 'static,
    ) -> JoinHandle<()> {
        std::thread::spawn(move || {
            let mut turn = self.lane;
            while !self.stop.load(Ordering::Relaxed) {
                if let Some(port) = self.serving.pick(turn) {
                    step(&self, port, turn);
                }
                turn += 1;
                std::thread::sleep(pause);
            }
        })
    }
}

fn task_id(body: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    value["id"].as_str().map(str::to_owned)
}

fn candidate(body: &[u8]) -> Option<String> {
    let value = serde_json::from_slice(body).unwrap_or(serde_json::Value::Null);
    match classify(Some(504), &value) {
        Submitted::CommitUnknown(candidate) => Some(candidate),
        _ => None,
    }
}

pub(super) fn is_no_route(body: &[u8]) -> bool {
    has_code(body, "no_route")
}

pub(super) fn has_code(body: &[u8], code: &str) -> bool {
    serde_json::from_slice::<serde_json::Value>(body).is_ok_and(|value| value["error"] == code)
}

#[cfg(test)]
mod tests {
    use super::{is_no_route, Stats};
    use std::time::Instant;

    #[test]
    fn an_unconfirmed_push_is_counted_apart_from_unexpected_responses() {
        let stats = Stats::default();
        let body = br#"{"error":"push_unconfirmed","message":"push was not confirmed and may have been delivered"}"#;
        stats.record("push", 1, Instant::now(), Ok((504, body.to_vec())));
        stats.record("audit", 1, Instant::now(), Ok((504, body.to_vec())));
        assert_eq!(stats.counts().unconfirmed, 1);
        assert_eq!(
            stats.unexpected().len(),
            1,
            "only push may report push_unconfirmed"
        );
    }

    #[test]
    fn only_the_no_route_code_counts_as_offline() {
        assert!(is_no_route(
            br#"{"error":"no_route","message":"no delivery route to the target"}"#
        ));
        assert!(!is_no_route(b"NoRoute"));
        assert!(!is_no_route(br#"{"error":"busy","message":"x"}"#));
        assert!(!is_no_route(br#"{"message":"no_route"}"#));
    }
}
