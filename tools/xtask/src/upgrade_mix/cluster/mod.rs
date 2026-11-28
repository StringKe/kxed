//! 三个容器挂在自建网络上，用固定 IP 互为 seeds；Task 库与业务库是挂在 `/var/lib/kxed` 的同一个 named volume 里的 SQLite 文件，三个容器在 OrbStack 或 Linux 的同一个内核上，文件锁与 WAL 共享内存照常生效。

mod args;
mod logs;
#[cfg(test)]
mod tests;

pub use args::{full_backend_env, Env, DATA, NODES, SECRETS};

use crate::support::{self, ports::Ports};
use anyhow::{ensure, Result};
use args::{container, run_args, shared_args, NETWORK, SUBNET, VOLUME};
use std::process::{Command, Output, Stdio};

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
    /// 某个 image 专用的环境项，覆盖 `app` 里同名的项。
    overrides: Vec<(String, &'static str, String)>,
    logs: tempfile::TempDir,
    saved: usize,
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
            overrides: Vec::new(),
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
        command.args(run_args(
            index,
            image,
            ports,
            &self.app_for(image),
            &self.names(),
        ));
        support::output(&mut command)?;
        self.nodes[index].running = true;
        image.clone_into(&mut self.nodes[index].image);
        Ok(())
    }

    /// 两个 revision 的 Task 存储 schema 不兼容时，两个 revision 各用自己的 Task 库，只共用业务库。
    pub fn override_env(&mut self, image: &str, key: &'static str, value: String) {
        self.overrides.push((image.to_owned(), key, value));
    }

    fn app_for(&self, image: &str) -> Env {
        let own = |key: &str| {
            self.overrides
                .iter()
                .any(|(by, name, _)| by == image && *name == key)
        };
        let mut app: Env = self
            .app
            .iter()
            .filter(|(key, _)| !own(key))
            .cloned()
            .collect();
        app.extend(
            self.overrides
                .iter()
                .filter(|(by, ..)| by == image)
                .map(|(_, key, value)| (*key, value.clone())),
        );
        app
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
        command.args(shared_args(self.app_for(image).iter(), &self.names()));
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

    /// 按 SIGKILL 停掉一个节点，不排空：它登记的连接与未投递的 outbox 行都留在原处。
    pub fn kill(&mut self, index: usize) -> Result<()> {
        let name = container(index);
        support::run(Command::new("docker").args(["kill", "--signal", "KILL", &name]))?;
        self.save_log(index)?;
        support::run(Command::new("docker").args(["rm", &name]))?;
        self.nodes[index].running = false;
        self.nodes[index].excluded = false;
        Ok(())
    }

    pub fn kill_all(&mut self) -> Result<()> {
        for index in 0..self.nodes.len() {
            if self.nodes[index].running {
                self.kill(index)?;
            }
        }
        Ok(())
    }

    pub fn remove(&mut self) {
        for node in &mut self.nodes {
            node.running = false;
        }
        clear_leftovers();
    }
}
