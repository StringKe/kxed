//! 本轮专用的数据源容器。每条 docker 命令都点名这里创建、名字带 `kxed-c4-` 前缀的容器，
//! 不按镜像或前缀批量操作，因此不会碰到主机上的其他容器。

mod network;
mod ready;

pub use network::Placement;

use super::client::host_secs;
use crate::support;
use anyhow::{bail, ensure, Context, Result};
use std::net::SocketAddrV4;
use std::process::{Command, Output};

const PREFIX: &str = "kxed-c4-";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Postgres,
    Mysql,
    Tidb,
    Redis,
    Valkey,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::Mysql => "mysql",
            Self::Tidb => "tidb",
            Self::Redis => "redis",
            Self::Valkey => "valkey",
        }
    }

    pub fn is_sql(self) -> bool {
        matches!(self, Self::Postgres | Self::Mysql | Self::Tidb)
    }

    fn image(self) -> &'static str {
        match self {
            Self::Postgres => "postgres:18.6-alpine",
            Self::Mysql => "pkg.sup-any.com/dockerhub/library/mysql:8.4",
            Self::Tidb => "pkg.sup-any.com/dockerhub/pingcap/tidb:v8.5.6",
            Self::Redis => "redis:8.10.1-alpine",
            Self::Valkey => "valkey/valkey:8.1.10-alpine",
        }
    }

    fn container_port(self) -> u16 {
        match self {
            Self::Postgres => 5432,
            Self::Mysql => 3306,
            Self::Tidb => 4000,
            Self::Redis | Self::Valkey => 6379,
        }
    }
}

pub struct Container {
    pub kind: Kind,
    name: String,
    endpoint: SocketAddrV4,
    password: String,
    removed: bool,
}

impl Container {
    pub fn start(kind: Kind, placement: &Placement) -> Result<Self> {
        let placed = placement.place(kind.container_port())?;
        let container = Self {
            kind,
            name: format!("{PREFIX}{}-{}", kind.name(), support::random_hex(4)?),
            endpoint: placed.endpoint,
            password: support::random_hex(16)?,
            removed: false,
        };
        let credential = match kind {
            Kind::Postgres => format!("POSTGRES_PASSWORD={}", container.password),
            Kind::Mysql => format!("MYSQL_ROOT_PASSWORD={}", container.password),
            Kind::Tidb | Kind::Redis | Kind::Valkey => String::new(),
        };
        let name = container.name.as_str();
        let mut args = vec!["run", "-d", "--name", name];
        args.extend(placed.args.iter().map(String::as_str));
        match kind {
            Kind::Postgres => args.extend(["-e", credential.as_str(), "-e", "POSTGRES_DB=kxed"]),
            Kind::Mysql => args.extend(["-e", credential.as_str(), "-e", "MYSQL_DATABASE=kxed"]),
            Kind::Tidb | Kind::Redis | Kind::Valkey => {}
        }
        args.push(kind.image());
        if !kind.is_sql() {
            let server = match kind {
                Kind::Valkey => "valkey-server",
                _ => "redis-server",
            };
            args.extend([server, "--appendonly", "yes", "--appendfsync", "always"]);
            args.extend(["--maxmemory-policy", "noeviction", "--requirepass"]);
            args.push(container.password.as_str());
        }
        println!(
            "+ docker run -d --name {name} {} {}",
            placed.args.join(" "),
            kind.image()
        );
        container.docker_quiet(&args)?;
        container.wait_ready()?;
        if placed.published {
            let target = format!("{}/tcp", kind.container_port());
            let published = container.docker_quiet(&["port", name, target.as_str()])?;
            let published = String::from_utf8_lossy(&published.stdout);
            let expected = format!(":{}", container.endpoint.port());
            ensure!(
                published
                    .lines()
                    .any(|line| line.trim().ends_with(&expected)),
                "{name} published {published:?}, expected host port {}",
                container.endpoint.port()
            );
        }
        Ok(container)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// SeaORM 与 SQL Task 存储的连接串；Redis/Valkey 给出 Task 存储按后端区分的 scheme。
    pub fn url(&self) -> String {
        let (password, endpoint) = (&self.password, self.endpoint);
        match self.kind {
            Kind::Postgres => format!("postgres://postgres:{password}@{endpoint}/kxed"),
            Kind::Mysql => format!("mysql://root:{password}@{endpoint}/kxed"),
            // 镜像单进程 unistore 只有无密码 root 与自带的 `test` 库，数据留在容器文件系统里，stop 后仍在。
            Kind::Tidb => format!("mysql://root@{endpoint}/test"),
            Kind::Redis => format!("redis://:{password}@{endpoint}/0"),
            Kind::Valkey => format!("valkey://:{password}@{endpoint}/0"),
        }
    }

    /// Redis plugin 与 session 对两种后端都用 `redis://`。
    pub fn plugin_url(&self) -> String {
        format!("redis://:{}@{}/0", self.password, self.endpoint)
    }

    pub fn stop(&self) -> Result<()> {
        self.docker(&["stop", "-t", "0", self.name.as_str()])
    }

    pub fn resume(&self) -> Result<()> {
        self.docker(&["start", self.name.as_str()])?;
        self.wait_ready()
    }

    pub fn pause(&self) -> Result<()> {
        self.docker(&["pause", self.name.as_str()])
    }

    pub fn unpause(&self) -> Result<()> {
        self.docker(&["unpause", self.name.as_str()])?;
        self.wait_ready()
    }

    pub fn blackhole(&self, image: &str) -> Result<()> {
        self.netfilter(image, "-I")
    }

    pub fn unblackhole(&self, image: &str) -> Result<()> {
        self.netfilter(image, "-D")?;
        self.wait_ready()
    }

    /// 辅助容器共享本容器的网络命名空间并持 NET_ADMIN 改规则，数据源容器自身不获得这项权限；
    /// 规则随命名空间一起消失，删除容器即清理。
    fn netfilter(&self, image: &str, action: &str) -> Result<()> {
        let network = format!("container:{}", self.name);
        let port = self.kind.container_port().to_string();
        self.docker(&[
            "run",
            "--rm",
            "--pull",
            "never",
            "--cap-add",
            "NET_ADMIN",
            "--network",
            network.as_str(),
            image,
            "iptables",
            action,
            "INPUT",
            "-p",
            "tcp",
            "--dport",
            port.as_str(),
            "-j",
            "DROP",
        ])
    }

    /// 结算失败时的现场：服务器时钟、每个 Task 的记录与过期索引分数。只对 KV 容器有意义。
    pub fn diagnose(&self, ids: &[&str]) -> String {
        let cli = match self.kind {
            Kind::Redis => "redis-cli",
            Kind::Valkey => "valkey-cli",
            Kind::Postgres | Kind::Mysql | Kind::Tidb => {
                return format!("{} holds no Task keys", self.name)
            }
        };
        let run = |command: &[&str]| -> String {
            let mut args = vec![
                "exec",
                self.name.as_str(),
                cli,
                "-a",
                self.password.as_str(),
                "--no-auth-warning",
            ];
            args.extend_from_slice(command);
            match self.docker_quiet(&args) {
                Ok(output) => String::from_utf8_lossy(&output.stdout)
                    .trim()
                    .replace('\n', " "),
                Err(error) => format!("{error:#}"),
            }
        };
        // 主机休眠后容器墙钟会前跳，保留期按服务器时间提前到期；并列两边时间才看得出来。
        let mut report = format!("{} TIME={} host={}", self.name, run(&["TIME"]), host_secs());
        for id in ids {
            let pattern = format!("*:task:{id}");
            let keys = run(&["--scan", "--pattern", pattern.as_str()]);
            report.push_str(&format!("\n  {id}: keys=[{keys}]"));
            for key in keys.split_whitespace() {
                let base = key.trim_end_matches(&format!(":task:{id}")).to_owned();
                let member = format!("task:{id}");
                let score = run(&["ZSCORE", &format!("{base}:expires"), member.as_str()]);
                report.push_str(&format!(
                    " m={} expires_score={score}",
                    run(&["HGET", key, "m"])
                ));
            }
        }
        report
    }

    /// 连同匿名数据卷一起删除；先尝试恢复暂停，冻结中的容器也能删掉。
    pub fn remove(&mut self) -> Result<()> {
        if self.removed {
            return Ok(());
        }
        let _ = self.docker_quiet(&["unpause", self.name.as_str()]);
        self.docker(&["container", "remove", "-f", "-v", self.name.as_str()])?;
        self.removed = true;
        Ok(())
    }

    fn docker(&self, args: &[&str]) -> Result<()> {
        println!("+ docker {}", args.join(" "));
        self.docker_quiet(args).map(|_| ())
    }

    /// 参数里没有点名本容器（或共享它的网络命名空间）的命令一律拒绝执行。
    fn docker_quiet(&self, args: &[&str]) -> Result<Output> {
        let targets = |arg: &&str| {
            *arg == self.name || arg.strip_prefix("container:") == Some(self.name.as_str())
        };
        ensure!(
            self.name.starts_with(PREFIX) && args.iter().any(targets),
            "refusing a docker command that does not target {}",
            self.name
        );
        let output = Command::new("docker")
            .args(args)
            .output()
            .context("could not run docker")?;
        if !output.status.success() {
            bail!(
                "docker {} {} failed with {}: {}",
                args.first().copied().unwrap_or_default(),
                self.name,
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(output)
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        if let Err(error) = self.remove() {
            eprintln!("could not remove {}: {error:#}", self.name);
        }
    }
}
