//! 多进程基准的实例启动器。`local` 在本机回环上拉起子进程；`docker` 让每个实例独占一个容器
//! （独立 netns、固定 IP、专属 cpuset）；`ssh` 让每个实例独占一台机器，走真实网络。

mod docker;
mod instance;
mod partition;
mod signal;
mod ssh;
mod vars;

use docker::{DockerConfig, Registry};
pub use instance::Instance;
use kxed::serde_json::{json, Value};
pub use partition::{Cut, Plane};
pub use signal::signal;
use ssh::SshConfig;
use std::ffi::OsString;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

/// worker 从这里读取监听与通告地址，local 模式固定为 127.0.0.1。
pub const HOST_ENV: &str = "KXED_BENCH_HOST";
/// 与 deploy 模板一致的 glibc arena 上限，被测进程按生产配置运行（见 deploy/README.md「内存分配器」）。
const ARENA_ENV: (&str, &str) = ("MALLOC_ARENA_MAX", "2");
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
    pub fn from_env() -> Result<Self, String> {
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
                let config = SshConfig::from_env()?;
                let cleaned = config.remove_leftovers()?;
                if cleaned > 0 {
                    eprintln!("LAUNCHER killed leftover benchmark processes on {cleaned} hosts");
                }
                Mode::Ssh(Arc::new(config))
            }
            Ok(other) => {
                return Err(format!(
                    "KXED_BENCH_LAUNCHER must be local, docker or ssh, got {other:?}"
                ))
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
            Mode::Docker(..) => "one container per instance in one Linux VM, each with its own network namespace, IP and cpuset",
            Mode::Ssh(_) => "one machine per instance on a private network",
        }
    }

    /// 跨实例延迟用各自的墙钟计算，多机时包含机器间的时钟偏差。
    pub fn clock(&self) -> &'static str {
        match self.mode {
            Mode::Local => "same-host Unix microseconds",
            Mode::Docker(..) => "one VM kernel clock shared by all containers; Unix microseconds",
            Mode::Ssh(_) => "per-machine Unix microseconds synchronized by NTP; cross-machine latency includes clock offset",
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
        if self.isolated() {
            fixed
        } else {
            0
        }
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
            env: vec![(ARENA_ENV.0.to_owned(), ARENA_ENV.1.into())],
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

pub struct Launch<'a> {
    launcher: &'a Launcher,
    index: usize,
    program: PathBuf,
    args: Vec<OsString>,
    env: Vec<(String, OsString)>,
    inherit_env: bool,
    workdir: Option<PathBuf>,
    stdio: [Stdio; 3],
}

impl Launch<'_> {
    pub fn arg(mut self, value: impl Into<OsString>) -> Self {
        self.args.push(value.into());
        self
    }

    pub fn env(mut self, key: &str, value: impl Into<OsString>) -> Self {
        self.env.push((key.to_owned(), value.into()));
        self
    }

    /// 只影响 local 模式；隔离模式的环境只来自显式设置。
    pub fn inherit_env(mut self) -> Self {
        self.inherit_env = true;
        self
    }

    pub fn workdir(mut self, directory: &Path) -> Self {
        self.workdir = Some(directory.to_path_buf());
        self
    }

    pub fn stdio(mut self, stdin: Stdio, stdout: Stdio, stderr: Stdio) -> Self {
        self.stdio = [stdin, stdout, stderr];
        self
    }

    pub fn spawn(self) -> Result<Instance, String> {
        let [stdin, stdout, stderr] = self.stdio;
        let (mut command, isolation) = match &self.launcher.mode {
            Mode::Local => {
                let mut command = tokio::process::Command::new(&self.program);
                if !self.inherit_env {
                    command.env_clear();
                }
                command
                    .args(&self.args)
                    .envs(self.env.iter().map(|(key, value)| (key, value)));
                if let Some(directory) = &self.workdir {
                    command.current_dir(directory);
                }
                (command, None)
            }
            Mode::Docker(config, registry) => {
                let args = config.run_args(
                    self.index,
                    &self.program,
                    &self.args,
                    &self.env,
                    self.workdir.as_deref(),
                )?;
                let name = DockerConfig::container(self.index);
                let generation = registry.claim(&name);
                let mut command = tokio::process::Command::new("docker");
                command.args(args);
                let container = instance::Container {
                    registry: registry.clone(),
                    name,
                    generation,
                };
                (command, Some(instance::Isolation::Container(container)))
            }
            Mode::Ssh(config) => {
                let command = config.command(
                    self.index,
                    &self.program,
                    &self.args,
                    &self.env,
                    self.workdir.as_deref(),
                )?;
                let target = config.target(self.index)?;
                (command, Some(instance::Isolation::Remote(target)))
            }
        };
        let child = command
            .stdin(stdin)
            .stdout(stdout)
            .stderr(stderr)
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| format!("spawn instance {}: {error}", self.index))?;
        Ok(Instance::new(child, isolation))
    }
}

/// worker 侧：读取控制器分配的实例地址。
pub fn bind_host() -> Result<IpAddr, String> {
    std::env::var(HOST_ENV)
        .map_err(|_| format!("{HOST_ENV} is required"))?
        .parse()
        .map_err(|_| format!("{HOST_ENV} must be an IP address"))
}
