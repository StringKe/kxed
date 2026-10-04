use super::{Container, Kind};
use anyhow::{bail, Result};
use std::io::Read;
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// MySQL 首次初始化要建系统库并重启一次，冷启动可达数十秒。
const READY_TIMEOUT: Duration = Duration::from_secs(180);

impl Container {
    /// 容器内客户端走 TCP：官方镜像初始化期间的临时服务不听网络，探测成功说明最终服务已就绪；
    /// 客户端使用的地址再单独确认一次。
    pub(super) fn wait_ready(&self) -> Result<()> {
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            if self.probe() && TcpStream::connect(self.endpoint).is_ok() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                bail!("{} was not ready within {:?}", self.name, READY_TIMEOUT);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    fn probe(&self) -> bool {
        let password_env = format!("MYSQL_PWD={}", self.password);
        let (name, password) = (self.name.as_str(), self.password.as_str());
        let (args, tail): (Vec<&str>, &[&str]) = match self.kind {
            Kind::Postgres => (
                vec!["exec", name, "pg_isready", "-h", "127.0.0.1"],
                &["-U", "postgres", "-d", "kxed"],
            ),
            Kind::Mysql => (
                vec!["exec", "-e", password_env.as_str(), name, "mysql"],
                &["-h127.0.0.1", "-uroot", "-e", "SELECT 1", "kxed"],
            ),
            Kind::Tidb => return self.greets(),
            Kind::Redis => (
                vec!["exec", name, "redis-cli", "-a", password],
                &["--no-auth-warning", "ping"],
            ),
            Kind::Valkey => (
                vec!["exec", name, "valkey-cli", "-a", password],
                &["--no-auth-warning", "ping"],
            ),
        };
        let args: Vec<&str> = args.into_iter().chain(tail.iter().copied()).collect();
        match self.docker_quiet(&args) {
            Ok(output) if self.kind.is_sql() => output.status.success(),
            Ok(output) => String::from_utf8_lossy(&output.stdout).trim() == "PONG",
            Err(_) => false,
        }
    }

    /// 镜像不带客户端；经发布端口时 docker 代理在服务未监听时也接受连接，收到服务端先发的握手包才算就绪。
    fn greets(&self) -> bool {
        let Ok(mut stream) = TcpStream::connect(self.endpoint) else {
            return false;
        };
        let mut header = [0_u8; 4];
        stream
            .set_read_timeout(Some(Duration::from_secs(1)))
            .is_ok()
            && stream.read_exact(&mut header).is_ok()
    }
}
