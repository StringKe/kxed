use super::client::{task_id, Client, Probe};
use super::outage::PROBE_MS;
use super::run::{Run, Task, POLL};
use anyhow::{anyhow, bail, ensure, Result};
use std::time::{Duration, Instant};

const READS_AFTER_RECOVERY: usize = 20;
/// 共享限流与存储的 503 带 `Retry-After: 1`；负载下连续几次 503 仍属暂时不可用。
const TRANSIENT: Duration = Duration::from_secs(5);
const REREADS: usize = 10;
const REREAD_INTERVAL: Duration = Duration::from_millis(50);

impl Run<'_> {
    /// 全部进程 ready、带同一 cookie 的 `/plugins` 逐个成功、每个进程都能提交新任务才算恢复；每个进程的探测提交沿用同一个键直到 200，确认未知的那次若已落盘，按键返回的就是它。
    pub fn recover(
        &mut self,
        since: Instant,
        bound: Duration,
        tasks: &mut Vec<Task>,
    ) -> Result<()> {
        let ports = self.ports();
        let mut last = String::new();
        let mut pending: Option<Vec<(usize, u16, String)>> = None;
        loop {
            ensure!(
                since.elapsed() <= bound,
                "not recovered within {}ms: {last}",
                bound.as_millis()
            );
            if pending.is_none() && self.resources_back(&ports, &mut last)? {
                let keyed = ports
                    .iter()
                    .map(|&(node, port)| (node, port, self.keys.next()))
                    .collect();
                pending = Some(keyed);
            }
            if let Some(nodes) = pending.as_mut() {
                nodes.retain(|(node, port, key)| {
                    let probe = self.client.submit(*port, PROBE_MS, key);
                    match task_id(&probe) {
                        Ok(id) => {
                            tasks.push(Task {
                                id,
                                millis: PROBE_MS,
                            });
                            false
                        }
                        Err(_) => {
                            last = format!("submission on node {node}: {}", probe.describe());
                            true
                        }
                    }
                });
                if nodes.is_empty() {
                    return Ok(());
                }
            }
            std::thread::sleep(POLL);
        }
    }

    fn resources_back(&mut self, ports: &[(usize, u16)], last: &mut String) -> Result<bool> {
        for &(node, port) in ports {
            let state = self.client.ready(port);
            if state != Some(200) {
                *last = format!("node {node} readyz={state:?}");
                return Ok(false);
            }
        }
        for &(node, port) in ports {
            let probe = self.client.plugins(port);
            if !self.visits.record(&probe, node)? {
                *last = format!("node {node} /plugins {}", probe.describe());
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// 轮流经各进程查询状态直到终态；终态必须是成功且结果等于提交的毫秒数。
    pub fn settle(&self, tasks: &[Task], since: Instant, bound: Duration) -> Result<()> {
        let ports = self.ports();
        let mut pending: Vec<&Task> = tasks.iter().collect();
        let mut turn = 0;
        while !pending.is_empty() {
            if since.elapsed() > bound {
                let ids: Vec<&str> = pending.iter().map(|task| task.id.as_str()).collect();
                bail!(
                    "{} tasks not terminal within {}ms: {ids:?}",
                    ids.len(),
                    bound.as_millis()
                );
            }
            let mut waiting = Vec::new();
            for task in pending {
                let port = ports[turn % ports.len()].1;
                turn += 1;
                match self.client.status(port, &task.id).as_deref() {
                    Some("succeeded") => verify(&self.client, port, task)?,
                    Some(status @ ("failed" | "cancelled" | "deadline_exceeded" | "lost")) => {
                        bail!("task {} ({}ms) ended {status}", task.id, task.millis)
                    }
                    _ => waiting.push(task),
                }
            }
            pending = waiting;
            if !pending.is_empty() {
                std::thread::sleep(POLL);
            }
        }
        // 终态只提交一次：每个进程反复读到的必须是同一个成功结果，恢复后任何一次读丢记录都算失败。
        let client = &self.client;
        std::thread::scope(|scope| {
            let handles: Vec<_> = ports
                .iter()
                .map(|&(_, port)| {
                    scope.spawn(move || -> Result<()> {
                        for _ in 0..READS_AFTER_RECOVERY {
                            for task in tasks {
                                verify(client, port, task)?;
                            }
                        }
                        Ok(())
                    })
                })
                .collect();
            handles.into_iter().try_for_each(|handle| {
                handle
                    .join()
                    .map_err(|_| anyhow!("read-back thread panicked"))?
            })
        })
    }
}

fn verify(client: &Client, port: u16, task: &Task) -> Result<()> {
    let probe = read_result(client, port, &task.id);
    if probe.status != Some(200) {
        let error = anyhow!("result of {} on {port}: {}", task.id, probe.describe());
        return Err(reread(client, port, task, error));
    }
    let body = probe.body;
    ensure!(
        body["outcome"] == "succeeded" && body["value"].as_u64() == Some(task.millis),
        "task {} ({}ms) on {port}: {body}",
        task.id,
        task.millis
    );
    Ok(())
}

/// 503 是 Task 存储或共享限流暂时不可用的合同应答（带 Retry-After），客户端按它重试；读不到记录或结果不符才是丢失。
fn read_result(client: &Client, port: u16, id: &str) -> Probe {
    let started = Instant::now();
    loop {
        let probe = client.result(port, id);
        if probe.status != Some(503) || started.elapsed() >= TRANSIENT {
            return probe;
        }
        std::thread::sleep(POLL);
    }
}

/// 读失败本身仍判失败；同端口连续重读区分瞬时与持续丢失，并附上该进程的结果读取与存储指标。
fn reread(client: &Client, port: u16, task: &Task, error: anyhow::Error) -> anyhow::Error {
    let status = client.status(port, &task.id);
    let recovered = (1..=REREADS).find(|_| {
        std::thread::sleep(REREAD_INTERVAL);
        client.result(port, &task.id).status == Some(200)
    });
    let rereads = match recovered {
        Some(attempt) => format!("readable again on re-read {attempt} after the first failure"),
        None => format!(
            "still unreadable after {REREADS} re-reads {}ms apart",
            REREAD_INTERVAL.as_millis()
        ),
    };
    let metrics = client.metrics(port).map_or_else(
        |error| format!("metrics unavailable: {error:#}"),
        |text| {
            text.lines()
                .filter(|line| {
                    [
                        "kxed_task_result_read_total",
                        "kxed_task_lookup_total",
                        "kxed_task_storage_",
                        "kxed_security_reject_total",
                        "kxed_auth_unavailable_total",
                    ]
                    .iter()
                    .any(|prefix| line.starts_with(prefix))
                })
                .collect::<Vec<_>>()
                .join("\n    ")
        },
    );
    error.context(format!(
        "status re-read right after: {status:?}; {rereads}\n    {metrics}"
    ))
}
