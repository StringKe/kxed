//! 分区场景的容器放置：每个 fly-tenant 进程独占一个容器（独立网络命名空间与固定 IP），共用一个具名卷里的 SQLite 文件；每条 docker 命令都点名本轮创建、带 `kxed-fly-partition-<id>` 前缀的资源，不按镜像或前缀批量操作。

use super::command::{environment, filter_table, node_environment, run_args, Node, GOSSIP_PORT};
use crate::support::{self, ports::Ports, registry};
use anyhow::{bail, ensure, Context, Result};
use std::io::Write;
use std::net::Ipv4Addr;
use std::process::{Command, Output, Stdio};

const PREFIX: &str = "kxed-fly-partition-";
/// macOS 主机的构建产物不能进 Linux 容器，容器内构建到独立 volume，不碰本机 `target/`。
const TARGET_VOLUME: &str = "kxed-fly-cluster-target";
const CARGO_VOLUME: &str = "kxed-fly-cluster-cargo";
const BINARY: &str = "/target/debug/kxed-example-fly-tenant";
pub const RUST_IMAGE_VARIABLE: &str = "KXED_FLY_CLUSTER_RUST_IMAGE";
const FIRST_HOST: u8 = 10;

/// 构建镜像兼作运行镜像：二进制与它链接的 glibc 来自同一个 Debian 版本。
pub fn rust_image() -> String {
    match std::env::var(RUST_IMAGE_VARIABLE) {
        Ok(image) if !image.trim().is_empty() => image.trim().to_owned(),
        _ => {
            let registry = registry::configured().unwrap_or_else(|| "docker.io".to_owned());
            format!("{registry}/library/rust:1.98.1-bookworm")
        }
    }
}

pub fn build_linux(image: &str) -> Result<()> {
    let root = support::workspace_root();
    let source = format!("{}:/src", root.display());
    let target = format!("{TARGET_VOLUME}:/target");
    let cargo = format!("{CARGO_VOLUME}:/cargo");
    support::run(Command::new("docker").args([
        "run",
        "--rm",
        "-v",
        source.as_str(),
        "-v",
        target.as_str(),
        "-v",
        cargo.as_str(),
        "-w",
        "/src",
        "-e",
        "CARGO_TARGET_DIR=/target",
        "-e",
        "CARGO_HOME=/cargo",
        image,
        "cargo",
        "build",
        "--locked",
        "-p",
        "kxed-example-fly-tenant",
    ]))
}

pub struct Placement {
    run: String,
    image: String,
    netfilter: String,
    network: Option<String>,
    volume: Option<String>,
    pub nodes: Vec<Node>,
}

impl Placement {
    /// 资源逐个登记，任一步失败时 Drop 只删已经建出来的部分。
    pub fn create(image: &str, netfilter: &str, count: usize) -> Result<Self> {
        let mut placement = Self {
            run: format!("{PREFIX}{}", support::random_hex(4)?),
            image: image.to_owned(),
            netfilter: netfilter.to_owned(),
            network: None,
            volume: None,
            nodes: Vec::new(),
        };
        let volume = format!("{}-data", placement.run);
        placement.docker(&["volume", "create", volume.as_str()])?;
        placement.volume = Some(volume);
        let subnet = placement.create_network()?;
        let mut ports = Ports::new()?;
        for index in 0..count {
            placement.nodes.push(Node {
                ip: Ipv4Addr::new(172, 30, subnet, FIRST_HOST + u8::try_from(index)?),
                http: ports.tcp()?,
                management: ports.tcp()?,
                name: format!("{}-node-{index}", placement.run),
            });
        }
        Ok(placement)
    }

    /// `--ip` 只能用在声明了子网的网络上；随机挑的网段与已有网络重叠时换一个再试。
    fn create_network(&mut self) -> Result<u8> {
        let mut last = String::new();
        for _ in 0..8 {
            let mut byte = [0_u8; 1];
            getrandom::fill(&mut byte)
                .map_err(|_| anyhow::anyhow!("system randomness unavailable"))?;
            let subnet = format!("172.30.{}.0/24", byte[0]);
            match self.docker(&[
                "network",
                "create",
                "--subnet",
                subnet.as_str(),
                self.run.as_str(),
            ]) {
                Ok(_) => {
                    self.network = Some(self.run.clone());
                    return Ok(byte[0]);
                }
                Err(error) => last = format!("{error:#}"),
            }
        }
        bail!("could not create docker network {}: {last}", self.run)
    }

    /// 配置根是编译期的 `/src/examples/fly-tenant`，运行容器同样把仓库挂在 `/src`。
    fn mounts(&self) -> Result<Vec<String>> {
        let volume = self
            .volume
            .as_deref()
            .context("data volume was not created")?;
        let root = support::workspace_root();
        Ok(vec![
            "-v".to_owned(),
            format!("{volume}:/data"),
            "-v".to_owned(),
            format!("{}:/src:ro", root.display()),
            "-v".to_owned(),
            format!("{TARGET_VOLUME}:/target:ro"),
            "-w".to_owned(),
            "/data".to_owned(),
        ])
    }

    /// 服务进程启动只迁移、不写演示数据：起集群前在一次性容器里 `migrate up` 再 `db seed --force`。
    pub fn seed(&self, env: &[(String, String)]) -> Result<()> {
        let name = format!("{}-seed", self.run);
        for command in [&["migrate", "up"][..], &["db", "seed", "--force"][..]] {
            let mut args = vec![
                "run".to_owned(),
                "--rm".to_owned(),
                "--name".to_owned(),
                name.clone(),
            ];
            args.extend(self.mounts()?);
            args.extend(environment(env));
            args.extend([self.image.clone(), BINARY.to_owned()]);
            args.extend(command.iter().map(|arg| (*arg).to_owned()));
            self.docker_owned(&args, env)?;
        }
        Ok(())
    }

    pub fn launch(&self, index: usize, env: &[(String, String)]) -> Result<()> {
        self.launch_binary(index, env, BINARY)
    }

    pub fn remove_node(&self, index: usize) -> Result<()> {
        self.docker(&["container", "remove", "-f", &self.nodes[index].name])?;
        Ok(())
    }

    pub fn launch_binary(
        &self,
        index: usize,
        env: &[(String, String)],
        binary: &str,
    ) -> Result<()> {
        let node = &self.nodes[index];
        let network = self.network.as_deref().context("network was not created")?;
        let mut args = run_args(node, network);
        args.extend(self.mounts()?);
        let seeds: Vec<String> = self
            .nodes
            .iter()
            .filter(|other| other.ip != node.ip)
            .map(|other| format!("{}:{GOSSIP_PORT}", other.ip))
            .collect();
        let mut all = env.to_vec();
        all.extend(node_environment(node, &seeds));
        args.extend(environment(&all));
        args.extend([self.image.clone(), binary.to_owned()]);
        self.docker_owned(&args, &all).map(|_| ())
    }

    /// 替换实例的整张 filter 表；`sources` 为空即清除分区规则。辅助容器共享实例的网络命名空间并持 NET_ADMIN。
    pub fn filter(&self, index: usize, sources: &[Ipv4Addr]) -> Result<()> {
        let network = format!("container:{}", self.nodes[index].name);
        let args = [
            "run",
            "--rm",
            "-i",
            "--pull",
            "never",
            "--cap-add",
            "NET_ADMIN",
            "--network",
            network.as_str(),
            self.netfilter.as_str(),
            "iptables-restore",
        ];
        self.ensure_targets(&args)?;
        println!(
            "+ docker {} < filter table dropping {sources:?}",
            args.join(" ")
        );
        let mut child = Command::new("docker")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("could not run docker")?;
        let mut stdin = child.stdin.take().context("iptables-restore stdin")?;
        stdin.write_all(filter_table(sources).as_bytes())?;
        drop(stdin);
        let output = child.wait_with_output()?;
        ensure!(
            output.status.success(),
            "iptables-restore in node {index} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(())
    }

    /// 停机窗口内以退出码 0 结束才算正常停机；`--init` 把 SIGTERM 转给应用并带回它的退出码。
    pub fn stop_all(&self) -> Result<()> {
        for node in &self.nodes {
            self.docker(&["stop", "-t", "30", node.name.as_str()])?;
            let output =
                self.docker(&["inspect", "-f", "{{.State.ExitCode}}", node.name.as_str()])?;
            let code = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            ensure!(
                code == "0",
                "{} exited with {code} after SIGTERM",
                node.name
            );
        }
        Ok(())
    }

    pub fn print_logs(&self) {
        for node in &self.nodes {
            match self.docker(&["logs", "--tail", "400", node.name.as_str()]) {
                Ok(output) => eprintln!(
                    "=== {} ===\n{}{}",
                    node.name,
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ),
                Err(error) => eprintln!("could not read logs of {}: {error:#}", node.name),
            }
        }
    }

    fn docker(&self, args: &[&str]) -> Result<Output> {
        let owned: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        self.docker_owned(&owned, &[])
    }

    /// 参数里没有点名本轮资源的命令一律拒绝执行。
    fn ensure_targets(&self, args: &[&str]) -> Result<()> {
        ensure!(
            args.iter().any(|arg| arg.contains(self.run.as_str())),
            "refusing a docker command that does not target {}",
            self.run
        );
        Ok(())
    }

    /// `env` 只进 docker CLI 的进程环境，参数里的 `-e NAME` 由 CLI 转给容器。
    fn docker_owned(&self, args: &[String], env: &[(String, String)]) -> Result<Output> {
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        self.ensure_targets(&borrowed)?;
        let mut command = Command::new("docker");
        command.args(args);
        for (key, value) in env {
            command.env(key, value);
        }
        support::output(&mut command)
    }
}

impl Drop for Placement {
    fn drop(&mut self) {
        let mut cleanup: Vec<Vec<String>> = self
            .nodes
            .iter()
            .map(|node| {
                Vec::from(["container", "remove", "-f", node.name.as_str()].map(str::to_owned))
            })
            .collect();
        if let Some(network) = self.network.take() {
            cleanup.push(Vec::from(
                ["network", "remove", network.as_str()].map(str::to_owned),
            ));
        }
        if let Some(volume) = self.volume.take() {
            cleanup.push(Vec::from(
                ["volume", "remove", "-f", volume.as_str()].map(str::to_owned),
            ));
        }
        for args in cleanup {
            if let Err(error) = self.docker_owned(&args, &[]) {
                eprintln!("could not clean up: {error:#}");
            }
        }
    }
}
