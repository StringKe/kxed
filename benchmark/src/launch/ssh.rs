use super::vars::{absolute, optional, required};
use kxed::serde_json::{json, Value};
use std::ffi::OsString;
use std::io::Write;
use std::net::{Ipv4Addr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;

pub(super) const VARIABLES: [&str; 4] = [
    "KXED_BENCH_SSH_HOSTS",
    "KXED_BENCH_SSH_USER",
    "KXED_BENCH_SSH_BINARY_DIR",
    "KXED_BENCH_SSH_NETFILTER",
];

/// 不分配终端：worker 的 stdin/stdout 就是控制协议，终端会改写换行并回显输入。
const SSH_OPTIONS: [&str; 11] = [
    "-T",
    "-o",
    "BatchMode=yes",
    "-o",
    "ConnectTimeout=5",
    "-o",
    "ServerAliveInterval=5",
    "-o",
    "StrictHostKeyChecking=accept-new",
    "-o",
    "LogLevel=ERROR",
];
const DEFAULT_PATH: &str = "PATH=/usr/local/bin:/usr/bin:/bin";

/// 实例 i 固定在第 i 台机器上，监听地址就是该机器的内网 IP。
pub(super) struct SshConfig {
    targets: Vec<Arc<Target>>,
    user: Option<String>,
    binary_dir: PathBuf,
    shared_dir: Option<PathBuf>,
    netfilter: bool,
}

pub(super) struct Target {
    host: Ipv4Addr,
    destination: String,
}

impl SshConfig {
    pub(super) fn from_env() -> Result<Self, String> {
        let user = optional("KXED_BENCH_SSH_USER")?;
        let targets = parse_hosts(&required("KXED_BENCH_SSH_HOSTS")?, user.as_deref())?;
        let config = Self {
            targets,
            user,
            binary_dir: absolute(
                "KXED_BENCH_SSH_BINARY_DIR",
                required("KXED_BENCH_SSH_BINARY_DIR")?,
            )?,
            shared_dir: optional("KXED_BENCH_SHARED_DIR")?
                .map(|value| absolute("KXED_BENCH_SHARED_DIR", value))
                .transpose()?,
            netfilter: match optional("KXED_BENCH_SSH_NETFILTER")?.as_deref() {
                None | Some("0") => false,
                Some("1") => true,
                Some(other) => {
                    return Err(format!(
                        "KXED_BENCH_SSH_NETFILTER must be 0 or 1, got {other:?}"
                    ))
                }
            },
        };
        config.check_controller()?;
        config.check_hosts()?;
        Ok(config)
    }

    /// 残留清理按 binary 目录杀进程，控制器从该目录运行在某台目标机上时会先杀掉自己。
    fn check_controller(&self) -> Result<(), String> {
        let current = std::env::current_exe().map_err(|error| error.to_string())?;
        if !current.starts_with(&self.binary_dir) {
            return Ok(());
        }
        match self
            .targets
            .iter()
            .find(|target| UdpSocket::bind((target.host, 0)).is_ok())
        {
            Some(target) => Err(format!(
                "controller {} runs on target {} from KXED_BENCH_SSH_BINARY_DIR; start it from another directory",
                current.display(),
                target.host
            )),
            None => Ok(()),
        }
    }

    /// 在拉起任何实例前确认每台机器可登录、binary 目录与共享目录存在，避免把配置错误拖成启动超时。
    fn check_hosts(&self) -> Result<(), String> {
        let mut check = format!("test -d {}", quote(&text(&self.binary_dir)?));
        if let Some(shared) = &self.shared_dir {
            check.push_str(&format!(" && test -d {}", quote(&text(shared)?)));
        }
        for target in &self.targets {
            let output = target.run(&check)?;
            if !output.status.success() {
                return Err(format!(
                    "{} lacks {} or the shared directory: {}",
                    target.destination,
                    self.binary_dir.display(),
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
        }
        Ok(())
    }

    /// 上一次运行被中断时，远端 worker 仍占着固定端口，R10 的分区规则也还留在主机 filter 表里。
    pub(super) fn remove_leftovers(&self) -> Result<usize, String> {
        let pattern = format!("^{}/", self.binary_dir.display());
        let command = format!("pkill -KILL -f {}", quote(&pattern));
        let killed = self
            .targets
            .iter()
            .filter(|target| {
                target
                    .run(&command)
                    .is_ok_and(|output| output.status.success())
            })
            .count();
        self.clear_partitions()?;
        Ok(killed)
    }

    pub(super) fn release(&self) {
        if let Err(error) = self.clear_partitions() {
            eprintln!("LAUNCHER could not clear partition rules: {error}");
        }
    }

    fn clear_partitions(&self) -> Result<(), String> {
        if !self.netfilter {
            return Ok(());
        }
        let empty = super::partition::filter_table(&[], super::partition::Plane::Both);
        let tables: Vec<_> = (0..self.targets.len())
            .map(|index| (index, empty.clone()))
            .collect();
        self.netfilter(&tables)
    }

    pub(super) fn target(&self, index: usize) -> Result<Arc<Target>, String> {
        self.targets.get(index).cloned().ok_or_else(|| {
            format!(
                "instance {index} has no host; KXED_BENCH_SSH_HOSTS lists {}",
                self.targets.len()
            )
        })
    }

    pub(super) fn host(&self, index: usize) -> Result<Ipv4Addr, String> {
        self.target(index).map(|target| target.host)
    }

    pub(super) fn shared_dir(&self) -> Result<&Path, String> {
        self.shared_dir.as_deref().ok_or_else(|| {
            "ssh launcher requires KXED_BENCH_SHARED_DIR mounted at the same path on every host"
                .into()
        })
    }

    pub(super) fn settings(&self) -> Value {
        let hosts: Vec<_> = self.targets.iter().map(|target| target.host).collect();
        json!({
            "hosts": hosts, "user": self.user, "binary_dir": self.binary_dir,
            "shared_dir": self.shared_dir, "pid_namespace": "per host", "netfilter": self.netfilter,
        })
    }

    pub(super) fn netfilter_unsupported(&self) -> Option<String> {
        (!self.netfilter).then(|| {
            "set KXED_BENCH_SSH_NETFILTER=1 on hosts with passwordless sudo iptables-restore and no other filter rules".into()
        })
    }

    /// `iptables-restore` 替换整张主机 filter 表，只适用于除分区规则外没有防火墙规则的专用测试机。
    /// 先在全部主机上启动再逐个等待，各主机规则生效时刻只差一次 ssh 建连的并发抖动。
    pub(super) fn netfilter(&self, tables: &[(usize, String)]) -> Result<(), String> {
        let mut children = Vec::with_capacity(tables.len());
        for (index, table) in tables {
            let target = self.target(*index)?;
            let mut child = Command::new("ssh")
                .args(SSH_OPTIONS)
                .arg(&target.destination)
                .arg("sudo -n iptables-restore")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|error| format!("ssh {} iptables-restore: {error}", target.destination))?;
            let mut stdin = child.stdin.take().ok_or("iptables-restore stdin")?;
            stdin
                .write_all(table.as_bytes())
                .map_err(|error| format!("iptables-restore stdin: {error}"))?;
            drop(stdin);
            children.push((target, child));
        }
        // 等完全部主机再报告：提前返回会让其余主机的规则状态无人确认。
        let failures: Vec<String> = children
            .into_iter()
            .filter_map(|(target, child)| match child.wait_with_output() {
                Ok(output) if output.status.success() => None,
                Ok(output) => Some(format!(
                    "iptables-restore on {} failed: {}",
                    target.host,
                    String::from_utf8_lossy(&output.stderr).trim()
                )),
                Err(error) => Some(format!("iptables-restore on {}: {error}", target.host)),
            })
            .collect();
        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures.join("; "))
        }
    }

    pub(super) fn command(
        &self,
        index: usize,
        program: &Path,
        args: &[OsString],
        env: &[(String, OsString)],
        workdir: Option<&Path>,
    ) -> Result<tokio::process::Command, String> {
        let name = program
            .file_name()
            .ok_or_else(|| format!("program {} has no file name", program.display()))?;
        let mut words = Vec::new();
        if let Some(directory) = workdir {
            words.push(format!("cd {} &&", quote(&text(directory)?)));
        }
        words.push("exec env -i".to_owned());
        if !env.iter().any(|(key, _)| key == "PATH") {
            words.push(DEFAULT_PATH.to_owned());
        }
        for (key, value) in env {
            let value = value
                .to_str()
                .ok_or_else(|| format!("environment {key} is not UTF-8"))?;
            words.push(quote(&format!("{key}={value}")));
        }
        words.push(quote(&text(&self.binary_dir.join(name))?));
        for arg in args {
            words.push(quote(arg.to_str().ok_or("argument is not UTF-8")?));
        }
        let mut command = tokio::process::Command::new("ssh");
        command
            .args(SSH_OPTIONS)
            .arg(&self.target(index)?.destination)
            .arg(words.join(" "));
        Ok(command)
    }
}

impl Target {
    pub(super) fn host(&self) -> Ipv4Addr {
        self.host
    }

    /// `name` 只来自已校验的信号名，拼进远端命令不会被当作 shell 语法。
    pub(super) fn signal(&self, pid: u32, name: &str, quietly: bool) -> Result<(), String> {
        let command = if quietly {
            format!("kill {name} {pid} 2>/dev/null; true")
        } else {
            format!("kill {name} {pid}")
        };
        let output = self.run(&command)?;
        if output.status.success() {
            return Ok(());
        }
        Err(format!(
            "kill {name} {pid} on {}: {}",
            self.host,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }

    fn run(&self, remote: &str) -> Result<Output, String> {
        Command::new("ssh")
            .args(SSH_OPTIONS)
            .arg(&self.destination)
            .arg(remote)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("ssh {}: {error}", self.destination))
    }
}

fn parse_hosts(value: &str, user: Option<&str>) -> Result<Vec<Arc<Target>>, String> {
    let mut targets: Vec<Arc<Target>> = Vec::new();
    for entry in value.split(',') {
        let host: Ipv4Addr = entry
            .trim()
            .parse()
            .map_err(|_| format!("KXED_BENCH_SSH_HOSTS entry {entry:?} must be an IPv4 address"))?;
        if targets.iter().any(|target| target.host == host) {
            return Err(format!(
                "KXED_BENCH_SSH_HOSTS lists {host} twice; instances on one host would share fixed ports"
            ));
        }
        let destination = match user {
            Some(user) => format!("{user}@{host}"),
            None => host.to_string(),
        };
        targets.push(Arc::new(Target { host, destination }));
    }
    Ok(targets)
}

fn text(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("path {} is not UTF-8", path.display()))
}

/// 远端命令由登录 shell 解析，每个参数整体放进单引号。
fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_are_unique_ipv4_and_arguments_survive_shell_parsing() {
        let targets = parse_hosts("10.50.0.11, 10.50.0.12", Some("ec2-user")).unwrap();
        assert_eq!(targets[1].destination, "ec2-user@10.50.0.12");
        assert!(parse_hosts("10.50.0.11,10.50.0.11", None).is_err());
        assert!(parse_hosts("kxed-test-01", None).is_err());
        assert_eq!(quote("a'b c"), r"'a'\''b c'");
    }
}
