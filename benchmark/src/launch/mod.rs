//! 多进程基准的实例启动器：`local` 在本机回环上拉起子进程；`docker` 让每个实例独占一个容器（独立 netns、固定 IP、专属 cpuset）；`ssh` 让每个实例独占一台机器，走真实网络。

mod docker;
mod instance;
mod machine;
mod partition;
mod signal;
mod spawn;
mod ssh;
mod vars;

use crate::baseline::HostProfile;
use docker::{DockerConfig, Registry};
pub use instance::Instance;
use kxed::serde_json::{Value, json};
pub use partition::{Cut, Plane};
pub use signal::signal;
pub use spawn::Launch;
use ssh::SshConfig;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, UdpSocket};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

/// worker 从这里读取监听与通告地址，local 模式固定为 127.0.0.1。
pub const HOST_ENV: &str = "KXED_BENCH_HOST";
/// 与 deploy 模板一致的 glibc arena 上限，被测进程按生产配置运行（见 deploy/README.md「内存分配器」）。
const ARENA_ENV: (&str, &str) = ("MALLOC_ARENA_MAX", "2");
/// docker 与 ssh 放置的端点不是回环，Fabric 没有 PSK 就拒绝启动；全部被测进程共用这一个 harness 密钥，本机与隔离放置因此测同一条带 PSK 的加密路径。
/// 取值满足 32 字节下限，harness 之外不复用。
pub const FABRIC_PSK: &str = "kxed-bench-harness-fabric-psk-32-bytes-or-more";
const FABRIC_PSK_ENV: &str = "KXED__FABRIC__PSK";
const LOCAL_HOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
/// 容器启动、ssh 建连与网络接入的耗时不属于被测对象，只加在启动屏障与启动超时上。
const ISOLATED_STARTUP_ALLOWANCE: Duration = Duration::from_secs(5);

/// 隔离模式每个实例独占网络地址，端口固定；local 模式仍用临时端口。
pub mod ports {
    pub const CLUSTER: u16 = 7900;
    pub const GOSSIP: u16 = 7901;
    pub const HTTP: u16 = 8080;
    pub const TCP: u16 = 9000;
    pub const UDP: u16 = 9001;
    pub const ECHO: u16 = 7000;
}

enum Mode {
    Local,
    Docker(Box<DockerConfig>, Arc<Registry>),
    Ssh(Arc<SshConfig>),
}

pub struct Launcher {
    mode: Mode,
}

impl Launcher {
    /// ssh 放置要求列出的全部主机同画像。
    pub fn from_env() -> Result<Self, String> {
        Self::configure(None)
    }

    /// 只有实例位 `0..measured` 承载被测进程；ssh 放置下之后的 late 实例位可以是不同画像，画像单独写进 `settings()`。
    pub fn from_env_measuring(measured: usize) -> Result<Self, String> {
        Self::configure(Some(measured))
    }

    fn configure(measured: Option<usize>) -> Result<Self, String> {
        let mode = match std::env::var("KXED_BENCH_LAUNCHER").as_deref() {
            Err(std::env::VarError::NotPresent) | Ok("local") => {
                if let Some(name) = docker::VARIABLES
                    .iter()
                    .chain(ssh::VARIABLES.iter())
                    .find(|name| std::env::var_os(name).is_some())
                {
                    return Err(format!(
                        "{name} only applies to an isolated KXED_BENCH_LAUNCHER; unset it for local runs"
                    ));
                }
                Mode::Local
            }
            Ok("docker") => {
                let config = DockerConfig::from_env()?;
                let removed = docker::remove_leftovers()?;
                if removed > 0 {
                    eprintln!(
                        "LAUNCHER removed {removed} leftover {}-* containers",
                        docker::RUN_PREFIX
                    );
                }
                Mode::Docker(Box::new(config), Arc::default())
            }
            Ok("ssh") => {
                let config = SshConfig::from_env(measured)?;
                let cleaned = config.remove_leftovers()?;
                if cleaned > 0 {
                    eprintln!("LAUNCHER killed leftover benchmark processes on {cleaned} hosts");
                }
                Mode::Ssh(Arc::new(config))
            }
            Ok(other) => {
                return Err(format!(
                    "KXED_BENCH_LAUNCHER must be local, docker or ssh, got {other:?}"
                ));
            }
            Err(error) => return Err(format!("KXED_BENCH_LAUNCHER: {error}")),
        };
        Ok(Self { mode })
    }

    pub fn kind(&self) -> &'static str {
        match self.mode {
            Mode::Local => "local",
            Mode::Docker(..) => "docker",
            Mode::Ssh(_) => "ssh",
        }
    }

    /// 每个实例是否拥有独立的网络地址与执行资源。
    pub fn isolated(&self) -> bool {
        !matches!(self.mode, Mode::Local)
    }

    pub fn topology(&self) -> &'static str {
        match self.mode {
            Mode::Local => "same host, ephemeral loopback sockets",
            Mode::Docker(..) => {
                "one container per instance in one Linux VM, each with its own network namespace, IP and cpuset"
            }
            Mode::Ssh(_) => "one machine per instance on a private network",
        }
    }

    /// 跨实例延迟用各自的墙钟计算，多机时包含机器间的时钟偏差。
    pub fn clock(&self) -> &'static str {
        match self.mode {
            Mode::Local => "same-host Unix microseconds",
            Mode::Docker(..) => "one VM kernel clock shared by all containers; Unix microseconds",
            Mode::Ssh(_) => {
                "per-machine Unix microseconds synchronized by NTP; cross-machine latency includes clock offset"
            }
        }
    }

    pub fn host(&self, index: usize) -> Result<IpAddr, String> {
        match &self.mode {
            Mode::Local => Ok(LOCAL_HOST),
            Mode::Docker(config, _) => config.host(index).map(IpAddr::V4),
            Mode::Ssh(config) => config.host(index).map(IpAddr::V4),
        }
    }

    /// 监听端口：隔离模式用固定端口，local 模式用 0 让内核分配。
    pub fn port(&self, fixed: u16) -> u16 {
        if self.isolated() { fixed } else { 0 }
    }

    /// local 模式持有一个已绑定的 socket，直到调用方在拉起进程前释放它。
    pub fn reserve_udp(&self, index: usize, fixed: u16) -> Result<Reservation, String> {
        if self.isolated() {
            return self.reserve_fixed(index, fixed);
        }
        let socket = UdpSocket::bind("127.0.0.1:0").map_err(|error| error.to_string())?;
        Ok(Reservation {
            address: socket.local_addr().map_err(|error| error.to_string())?,
            _udp: Some(socket),
            _tcp: None,
        })
    }

    pub fn reserve_tcp(&self, index: usize, fixed: u16) -> Result<Reservation, String> {
        if self.isolated() {
            return self.reserve_fixed(index, fixed);
        }
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|error| error.to_string())?;
        Ok(Reservation {
            address: listener.local_addr().map_err(|error| error.to_string())?,
            _udp: None,
            _tcp: Some(listener),
        })
    }

    fn reserve_fixed(&self, index: usize, port: u16) -> Result<Reservation, String> {
        Ok(Reservation {
            address: SocketAddr::new(self.host(index)?, port),
            _udp: None,
            _tcp: None,
        })
    }

    pub fn startup_allowance(&self) -> Duration {
        if self.isolated() {
            ISOLATED_STARTUP_ALLOWANCE
        } else {
            Duration::ZERO
        }
    }

    /// 控制器与实例都要读写的目录：隔离模式必须位于所有实例共享的挂载内。
    pub fn work_root(&self) -> Result<PathBuf, String> {
        let shared = match &self.mode {
            Mode::Local => return Ok(std::env::temp_dir()),
            Mode::Docker(config, _) => config.shared_dir()?,
            Mode::Ssh(config) => config.shared_dir()?,
        };
        std::fs::create_dir_all(shared)
            .map_err(|error| format!("create {}: {error}", shared.display()))?;
        Ok(shared.to_path_buf())
    }

    /// 运行被测进程的硬件画像：docker 按每实例 cpuset 计 vCPU，ssh 带上远端主机画像。
    pub fn host_profile(&self) -> HostProfile {
        let controller = HostProfile::local().with_launcher(self.kind());
        match &self.mode {
            Mode::Local => controller,
            Mode::Docker(config, _) => controller.with_cpus(config.cpus_per_node()),
            Mode::Ssh(config) => controller.with_workers(config.profile().clone()),
        }
    }

    pub fn settings(&self) -> Value {
        match &self.mode {
            Mode::Local => Value::Null,
            Mode::Docker(config, _) => config.settings(),
            Mode::Ssh(config) => config.settings(),
        }
    }

    pub fn instances(&self, count: usize) -> Result<Value, String> {
        (0..count)
            .map(|index| {
                let cpuset = match &self.mode {
                    Mode::Docker(config, _) => Some(config.cpuset(index)?),
                    Mode::Local | Mode::Ssh(_) => None,
                };
                Ok(json!({"index": index, "host": self.host(index)?, "cpuset": cpuset}))
            })
            .collect::<Result<Vec<_>, String>>()
            .map(Value::Array)
    }

    pub fn launch(&self, index: usize, program: impl Into<PathBuf>) -> Launch<'_> {
        Launch {
            launcher: self,
            index,
            program: program.into(),
            args: Vec::new(),
            env: vec![
                (ARENA_ENV.0.to_owned(), ARENA_ENV.1.into()),
                (FABRIC_PSK_ENV.to_owned(), FABRIC_PSK.into()),
            ],
            inherit_env: false,
            workdir: None,
            stdio: [Stdio::inherit(), Stdio::inherit(), Stdio::inherit()],
        }
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        match &self.mode {
            Mode::Docker(_, registry) => registry.release_all(),
            Mode::Ssh(config) => config.release(),
            Mode::Local => {}
        }
    }
}

pub struct Reservation {
    pub address: SocketAddr,
    _udp: Option<UdpSocket>,
    _tcp: Option<TcpListener>,
}

/// worker 侧：读取控制器分配的实例地址。
pub fn bind_host() -> Result<IpAddr, String> {
    std::env::var(HOST_ENV)
        .map_err(|_| format!("{HOST_ENV} is required"))?
        .parse()
        .map_err(|_| format!("{HOST_ENV} must be an IP address"))
}

/// 裸 kxed 对照组绑定 [`bind_host`] 这类非回环地址且不注册 SecurityPlugin：显式承认，并把运维端点放到回环 management 端口。
pub fn bare_kxed_loader() -> Result<kxed::config::ConfigLoader, String> {
    let mut loader = kxed::config::ConfigLoader::testing();
    for (key, value) in [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "127.0.0.1:0"),
        ("server.tcp.bind", "127.0.0.1:0"),
        ("server.udp.bind", "127.0.0.1:0"),
        ("server.management.bind", "127.0.0.1:0"),
        ("server.http.allow_without_security", "true"),
        ("tasks.storage.url", "sqlite::memory:"),
    ] {
        loader = loader
            .with_override(key, value)
            .map_err(|error| error.to_string())?;
    }
    Ok(loader)
}
