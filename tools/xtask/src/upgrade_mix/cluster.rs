//! 三个容器挂在自建网络上，用固定 IP 互为 seeds；Task 库与业务库是挂在 `/var/lib/kxed` 的同一个
//! named volume 里的 SQLite 文件，三个容器在 OrbStack 或 Linux 的同一个内核上，文件锁与 WAL 共享内存照常生效。

use crate::support::config_layer::{FULL_BACKEND_PROCESS_LOCAL, PROCESS_LOCAL_KEY};
use crate::support::{self, ports::Ports};
use anyhow::{ensure, Result};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

pub const NODES: usize = 3;
const NETWORK: &str = "kxed-upgrade-mix";
const SUBNET: &str = "172.31.97.0/24";
const VOLUME: &str = "kxed-upgrade-mix-data";
pub const DATA: &str = "/var/lib/kxed";
const CLUSTER_PORT: u16 = 7900;
const GOSSIP_PORT: u16 = 7901;
/// full-backend 的密钥；经 `--env NAME` 从 docker CLI 的环境传入，取值不出现在 argv 里。
pub const SECRETS: [&str; 3] = [
    "KXED__AUTH__JWT__SECRET",
    "KXED__SESSION__COOKIE__PROTECTION__KEY",
    "KXED__FABRIC__PSK",
];

pub type Env = Vec<(&'static str, String)>;

pub struct Node {
    pub index: usize,
    pub http: u16,
    pub management: u16,
    /// 最近一次 `launch` 用的 image tag。
    pub image: String,
    running: bool,
    /// 被 Hello 拒绝的新进程：容器在跑，但不承接请求，探测与提交都绕开它。
    excluded: bool,
}

impl Node {
    pub fn serving(&self) -> bool {
        self.running && !self.excluded
    }
}

pub struct Cluster {
    pub nodes: Vec<Node>,
    secrets: Env,
    app: Env,
    logs: tempfile::TempDir,
    saved: usize,
}

pub fn container(index: usize) -> String {
    format!("{NETWORK}-{index}")
}

pub fn ip(index: usize) -> Ipv4Addr {
    let host = u8::try_from(10 + index).expect("the node index fits the subnet");
    Ipv4Addr::new(172, 31, 97, host)
}

fn fabric_env(index: usize) -> Env {
    let address = ip(index);
    let seeds: Vec<String> = (0..NODES)
        .filter(|other| *other != index)
        .map(|other| format!("{}:{GOSSIP_PORT}", ip(other)))
        .collect();
    vec![
        (
            "KXED__FABRIC__CLUSTER__BIND",
            format!("{address}:{CLUSTER_PORT}"),
        ),
        (
            "KXED__FABRIC__GOSSIP__BIND",
            format!("{address}:{GOSSIP_PORT}"),
        ),
        ("KXED__FABRIC__SEEDS", seeds.join(",")),
        (
            "KXED__FABRIC__PLACEMENT__QUORUM",
            (NODES / 2 + 1).to_string(),
        ),
    ]
}

pub fn full_backend_env() -> Env {
    vec![
        (
            "KXED__TASKS__STORAGE__URL",
            format!("sqlite://{DATA}/tasks.sqlite?mode=rwc"),
        ),
        // 业务账本（durable 订阅者与 Cron tick 各写的行）放在同一个 volume 里，新旧进程读写同一份。
        (
            "KXED__DATABASE__URL",
            format!("sqlite://{DATA}/business.sqlite?mode=rwc"),
        ),
        ("KXED__TASKS__STORAGE__LEASE_DURATION", "3s".to_owned()),
        ("KXED__TASKS__STORAGE__POLL_INTERVAL", "50ms".to_owned()),
        (PROCESS_LOCAL_KEY, FULL_BACKEND_PROCESS_LOCAL.to_owned()),
        ("KXED__SECURITY__TRUSTED_PROXY__POLICY", "peer".to_owned()),
        // 全部负载来自 docker 网关一个限流键；本场景验证混跑，不验证按 IP 限流。
        (
            "KXED__SECURITY__RATE_LIMIT__REQUESTS_PER_SECOND",
            "20000".to_owned(),
        ),
        ("KXED__SECURITY__RATE_LIMIT__BURST", "40000".to_owned()),
    ]
}

/// 一个承接请求的节点容器；`app` 是应用自己的环境，密钥只写名字。
pub fn run_args(
    index: usize,
    image: &str,
    (http, management): (u16, u16),
    app: &Env,
    secrets: &[&str],
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "run".to_owned(),
        "--detach".to_owned(),
        "--name".to_owned(),
        container(index),
        "--label".to_owned(),
        format!("{NETWORK}=1"),
        "--network".to_owned(),
        NETWORK.to_owned(),
        "--ip".to_owned(),
        ip(index).to_string(),
        "--publish".to_owned(),
        format!("127.0.0.1:{http}:8080"),
        "--publish".to_owned(),
        format!("127.0.0.1:{management}:9090"),
    ];
    args.extend(shared_args(fabric_env(index).iter().chain(app), secrets));
    args.push(image.to_owned());
    args
}

fn shared_args<'a>(
    env: impl Iterator<Item = &'a (&'static str, String)>,
    secrets: &[&str],
) -> Vec<String> {
    let mut args = vec!["--volume".to_owned(), format!("{VOLUME}:{DATA}")];
    for (key, value) in env {
        args.extend(["--env".to_owned(), format!("{key}={value}")]);
    }
    for name in secrets {
        args.extend(["--env".to_owned(), (*name).to_owned()]);
    }
    args
}

/// 上一次中断留下的容器、网络与 volume 先删掉，共享库从空开始；不存在时 docker 返回失败，忽略。
fn clear_leftovers() {
    let quiet = |args: &[&str]| {
        let _ = Command::new("docker")
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    };
    for index in 0..NODES {
        quiet(&["rm", "--force", &container(index)]);
    }
    quiet(&["network", "rm", NETWORK]);
    quiet(&["volume", "rm", VOLUME]);
}

impl Cluster {
    /// `secrets` 是名字与取值，`app` 是每个容器都带的应用环境。
    pub fn create(secrets: Env, app: Env) -> Result<Self> {
        clear_leftovers();
        support::run(
            Command::new("docker").args(["network", "create", "--subnet", SUBNET, NETWORK]),
        )?;
        support::run(Command::new("docker").args(["volume", "create", VOLUME]))?;
        let mut ports = Ports::new()?;
        let nodes = (0..NODES)
            .map(|index| {
                Ok(Node {
                    index,
                    http: ports.tcp()?,
                    management: ports.tcp()?,
                    image: String::new(),
                    running: false,
                    excluded: false,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        drop(ports);
        Ok(Self {
            nodes,
            secrets,
            app,
            logs: tempfile::Builder::new()
                .prefix("kxed-upgrade-mix-logs-")
                .tempdir()?,
            saved: 0,
        })
    }

    pub fn serving(&self) -> impl Iterator<Item = &Node> {
        self.nodes.iter().filter(|node| node.serving())
    }

    pub fn running(&self) -> impl Iterator<Item = &Node> {
        self.nodes.iter().filter(|node| node.running)
    }

    pub fn launch(&mut self, index: usize, image: &str) -> Result<()> {
        let node = &self.nodes[index];
        ensure!(!node.running, "node {index} is still running");
        let ports = (node.http, node.management);
        let mut command = self.docker();
        command.args(run_args(index, image, ports, &self.app, &self.names()));
        support::output(&mut command)?;
        self.nodes[index].running = true;
        image.clone_into(&mut self.nodes[index].image);
        Ok(())
    }

    fn names(&self) -> Vec<&'static str> {
        self.secrets.iter().map(|(name, _)| *name).collect()
    }

    fn docker(&self) -> Command {
        let mut command = Command::new("docker");
        for (name, value) in &self.secrets {
            command.env(name, value);
        }
        command
    }

    /// 在同一网络与 volume 上跑一次运维命令（迁移、种子数据），不带 Fabric 地址，返回它的输出。
    pub fn once(&self, image: &str, args: &[&str]) -> Result<Output> {
        let mut command = self.docker();
        command.args(["run", "--rm", "--network", NETWORK]);
        command.args(shared_args(self.app.iter(), &self.names()));
        command.arg(image).args(args);
        support::output(&mut command)
    }

    pub fn exclude(&mut self, index: usize) {
        self.nodes[index].excluded = true;
    }

    pub fn include(&mut self, index: usize) {
        self.nodes[index].excluded = false;
    }

    /// `docker stop` 发 SIGTERM，进程排空在途请求与 Task 后应以 0 退出；非 0 说明混跑下的停机出了错。
    pub fn stop(&mut self, index: usize) -> Result<()> {
        let name = container(index);
        support::run(Command::new("docker").args(["stop", "--time", "40", &name]))?;
        let inspect = support::output(Command::new("docker").args([
            "inspect",
            "--format",
            "{{.State.ExitCode}}",
            &name,
        ]))?;
        self.save_log(index)?;
        support::run(Command::new("docker").args(["rm", &name]))?;
        self.nodes[index].running = false;
        self.nodes[index].excluded = false;
        let code = String::from_utf8_lossy(&inspect.stdout).trim().to_owned();
        ensure!(code == "0", "node {index} exited with {code} after SIGTERM");
        Ok(())
    }

    fn save_log(&mut self, index: usize) -> Result<()> {
        let output = Command::new("docker")
            .args(["logs", &container(index)])
            .output()?;
        self.saved += 1;
        let path = self
            .logs
            .path()
            .join(format!("{:03}-node-{index}.log", self.saved));
        let mut text = output.stdout;
        text.extend(output.stderr);
        std::fs::write(&path, text)?;
        Ok(())
    }

    /// 已停机容器的日志在停机时存下，运行中的这里现取一份。
    pub fn logs(&mut self) -> Result<Vec<PathBuf>> {
        let running: Vec<usize> = self
            .nodes
            .iter()
            .filter(|node| node.running)
            .map(|node| node.index)
            .collect();
        for index in running {
            self.save_log(index)?;
        }
        let mut logs: Vec<PathBuf> = std::fs::read_dir(self.logs.path())?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .collect();
        logs.sort();
        Ok(logs)
    }

    pub fn print_logs(&mut self) {
        for log in self.logs().unwrap_or_default() {
            eprintln!(
                "=== {} ===\n{}",
                log.display(),
                support::failure_log_tail(&log)
            );
        }
    }

    pub fn remove(&mut self) {
        for node in &mut self.nodes {
            node.running = false;
        }
        clear_leftovers();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_node_gets_a_fixed_address_and_the_others_as_seeds() {
        let image = "kxed-upgrade-mix:abc";
        let args = run_args(1, image, (20001, 20002), &full_backend_env(), &SECRETS).join(" ");
        for expected in [
            "--name kxed-upgrade-mix-1",
            "--ip 172.31.97.11",
            "--publish 127.0.0.1:20001:8080",
            "--publish 127.0.0.1:20002:9090",
            "--volume kxed-upgrade-mix-data:/var/lib/kxed",
            "--env KXED__TASKS__STORAGE__URL=sqlite:///var/lib/kxed/tasks.sqlite?mode=rwc",
            "--env KXED__DATABASE__URL=sqlite:///var/lib/kxed/business.sqlite?mode=rwc",
            "--env KXED__FABRIC__CLUSTER__BIND=172.31.97.11:7900",
            "--env KXED__FABRIC__SEEDS=172.31.97.10:7901,172.31.97.12:7901",
            "--env KXED__FABRIC__PLACEMENT__QUORUM=2",
            "--env KXED__FABRIC__PSK kxed-upgrade-mix:abc",
        ] {
            assert!(args.contains(expected), "{expected} missing from {args}");
        }
        assert!(args.ends_with(" kxed-upgrade-mix:abc"), "{args}");
        for secret in SECRETS {
            assert!(
                !args.contains(&format!("{secret}=")),
                "{secret} must not carry its value in argv"
            );
        }
    }
}
