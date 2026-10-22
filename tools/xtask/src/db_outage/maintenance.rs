//! C4 的维护状态一步：故障前 `down`，故障期间业务请求仍得 503 `maintenance`、`/healthz` 为 200，
//! 库回来后 `up`，全部进程在读取间隔加一次读取期限内回到 200。命令进程只带共享存储的连接串与密钥，
//! 不带集群键：按多进程部署写了集群键时 `down` 与 `up` 会被拒绝。

use super::bounds;
use super::docker::Container;
use super::outage::Fault;
use crate::protocol::http::request_for;
use anyhow::{bail, ensure, Result};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(100);
/// 故障持续到维护读取循环至少读失败一轮，状态才算在读取失败时保持。
const HOLD: Duration = Duration::from_secs(3);

pub struct Control {
    pub binary: PathBuf,
    pub directory: PathBuf,
    pub env: Vec<(String, String)>,
}

impl Control {
    fn run(&self, args: &[&str]) -> Result<String> {
        let mut command = Command::new(&self.binary);
        command.current_dir(&self.directory).env_clear().args(args);
        for (key, value) in &self.env {
            command.env(key, value);
        }
        let output = command.output()?;
        ensure!(
            output.status.success(),
            "{} exited with {}: {}{}",
            args.join(" "),
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn down(&self) -> Result<()> {
        let printed = self.run(&["down", "--force", "--retry", "1"])?;
        ensure!(
            printed.contains("shared"),
            "down did not write the shared control row: {printed}"
        );
        Ok(())
    }

    fn up(&self) -> Result<()> {
        self.run(&["up"]).map(drop)
    }
}

pub struct Step<'a> {
    pub label: &'a str,
    pub control: &'a Control,
    pub ports: Vec<u16>,
    /// 业务路径，库健康时回 200。
    pub path: &'a str,
}

struct Reply {
    status: Option<u16>,
    maintenance: bool,
    elapsed: Duration,
}

fn get(port: u16, path: &str) -> Reply {
    let started = Instant::now();
    let response = request_for(port, "GET", path, &[], bounds::client_timeout());
    let elapsed = started.elapsed();
    match response {
        Ok(response) => Reply {
            status: Some(response.status),
            maintenance: String::from_utf8_lossy(&response.body).contains("maintenance"),
            elapsed,
        },
        Err(_) => Reply {
            status: None,
            maintenance: false,
            elapsed,
        },
    }
}

impl Step<'_> {
    fn all(
        &self,
        expect: impl Fn(&Reply) -> bool,
        since: Instant,
        bound: Duration,
        what: &str,
    ) -> Result<Duration> {
        loop {
            let replies: Vec<Reply> = self
                .ports
                .iter()
                .map(|port| get(*port, self.path))
                .collect();
            if replies.iter().all(&expect) {
                return Ok(since.elapsed());
            }
            if since.elapsed() > bound {
                let states: Vec<(Option<u16>, bool)> = replies
                    .iter()
                    .map(|reply| (reply.status, reply.maintenance))
                    .collect();
                bail!(
                    "{} {what} was not reached within {}ms: {states:?}",
                    self.label,
                    bound.as_millis()
                );
            }
            std::thread::sleep(POLL);
        }
    }

    /// 故障期间业务路径回 503 `maintenance` 并在上限内返回，`/healthz` 回 200。
    fn held(&self) -> Result<()> {
        for port in &self.ports {
            let reply = get(*port, self.path);
            ensure!(
                reply.status == Some(503) && reply.maintenance && reply.elapsed <= bounds::request(),
                "{} node {port} left maintenance during the outage: status={:?} maintenance={} after {}ms",
                self.label,
                reply.status,
                reply.maintenance,
                reply.elapsed.as_millis()
            );
            let health = get(*port, "/healthz");
            ensure!(
                health.status == Some(200) && health.elapsed <= bounds::request(),
                "{} /healthz on {port} answered {:?} after {}ms",
                self.label,
                health.status,
                health.elapsed.as_millis()
            );
        }
        Ok(())
    }

    /// `check(Some(bound))` 等全部进程的 `/readyz` 在 `bound` 内回到 200，`check(None)` 只确认进程都还在。
    pub fn run(
        &self,
        store: &Container,
        fault: Fault<'_>,
        mut check: impl FnMut(Option<Duration>) -> Result<()>,
    ) -> Result<()> {
        let follow = bounds::maintenance_follow();
        self.control.down()?;
        let entered = self.all(
            |reply| reply.status == Some(503) && reply.maintenance,
            Instant::now(),
            follow,
            "maintenance",
        )?;
        fault.inject(store)?;
        let injected = Instant::now();
        let held = self.held().and_then(|()| {
            std::thread::sleep(HOLD);
            self.held()
        });
        let down = injected.elapsed();
        let backlog = fault.retransmit_backlog(down);
        fault.clear(store)?;
        held?;
        check(None)?;
        check(Some(bounds::recovery(store.kind) + backlog))?;
        crate::protocol::retry("up", bounds::recovery(store.kind), || self.control.up())?;
        let lifted = self.all(
            |reply| reply.status == Some(200),
            Instant::now(),
            follow,
            "200 after up",
        )?;
        check(None)?;
        println!(
            "{} maintenance PASS entered={}ms held={}ms lifted={}ms bound={}ms",
            self.label,
            entered.as_millis(),
            down.as_millis(),
            lifted.as_millis(),
            follow.as_millis()
        );
        Ok(())
    }
}

impl super::run::Run<'_> {
    pub fn maintenance(
        &mut self,
        store: &Container,
        fault: Fault<'_>,
        control: &Control,
    ) -> Result<()> {
        let label = format!("C4 {} {}-{}", self.label, fault.name(), store.kind.name());
        let step = Step {
            label: &label,
            control,
            ports: self.ports().into_iter().map(|(_, port)| port).collect(),
            path: "/plugins",
        };
        step.run(store, fault, |bound| match bound {
            Some(bound) => self.wait_readiness(200, Instant::now(), bound).map(drop),
            None => self.ensure_alive(),
        })
    }
}
