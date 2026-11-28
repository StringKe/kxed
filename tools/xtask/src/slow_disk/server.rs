//! 服务器侧慢盘：PostgreSQL、MySQL、TiDB（TiKV）、Redis 与 Valkey 专用容器的数据目录放在 loop ext4 上，周期 `fsfreeze`。
//! loop 卷由 privileged 辅助容器在 docker 主机上挂载，经 rshared 传播给数据源容器，xtask 自身不需要 root。
//! 每条 docker 命令都点名本轮创建、名字带 `kxed-c5-` 前缀的辅助容器。

use crate::db_outage::docker::{Container, Kind, Mount, Placement, TikvCluster};
use crate::support;
use anyhow::{bail, ensure, Context, Result};
use std::process::Command;
use std::time::Duration;

pub const NAMES: [&str; 5] = ["pg", "mysql", "tidb", "redis", "valkey"];

const PREFIX: &str = "kxed-c5-";
/// docker 主机上的父目录，辅助容器以 rshared 挂进来，每轮在下面建以随机 id 命名的子目录。
const HOST_ROOT: &str = "/var/lib/kxed-c5";
const IMAGE: &str = "debian:bookworm";
/// MySQL 8.4 的系统表空间与 redo 约占 210 MiB，TiKV 启动后约占 154 MiB。
const SIZE_MIB: u32 = 1024;

enum Server {
    Single(Container),
    Tidb(TikvCluster),
}

/// 字段按 drop 顺序声明：数据源容器先删，卷才卸得掉。
pub struct ServerDisk {
    server: Server,
    freezer: Freezer,
}

impl ServerDisk {
    pub fn create(name: &str) -> Result<Self> {
        let kind = match name {
            "pg" => Kind::Postgres,
            "mysql" => Kind::Mysql,
            "tidb" => Kind::Tidb,
            "redis" => Kind::Redis,
            "valkey" => Kind::Valkey,
            other => bail!("unknown slow-disk server {other}"),
        };
        let freezer = Freezer::create()?;
        let mount = Mount::Bind(freezer.source());
        let placement = Placement::from_env()?;
        let server = match kind {
            Kind::Tidb => Server::Tidb(TikvCluster::start(&placement, &mount)?),
            kind => Server::Single(Container::start_with(kind, &placement, Some(mount))?),
        };
        Ok(Self { server, freezer })
    }

    pub fn storage_url(&self) -> String {
        match &self.server {
            Server::Single(container) => container.url(),
            Server::Tidb(cluster) => cluster.tidb.url(),
        }
    }

    /// 解冻后 TiDB 对 TiKV 的请求还在退避，本机写满场景实测约 45s 才恢复。
    pub fn recovery(&self) -> Duration {
        match &self.server {
            Server::Single(_) => Duration::from_secs(30),
            Server::Tidb(_) => Duration::from_secs(90),
        }
    }

    pub fn server_log(&self) -> String {
        match &self.server {
            Server::Single(container) => container.log_tail(),
            Server::Tidb(cluster) => cluster.log_tail(),
        }
    }

    pub fn freeze(&self) -> Result<Frozen<'_>> {
        self.freezer
            .run(&format!("fsfreeze -f {}", self.freezer.mount()))?;
        Ok(Frozen {
            freezer: &self.freezer,
            active: true,
        })
    }
}

/// 失败或 panic 时由 Drop 解冻：阻塞在冻结卷上的服务器进程要等解冻才能被删掉。
pub struct Frozen<'a> {
    freezer: &'a Freezer,
    active: bool,
}

impl Frozen<'_> {
    pub fn thaw(mut self) -> Result<()> {
        self.freezer.thaw()?;
        self.active = false;
        Ok(())
    }
}

impl Drop for Frozen<'_> {
    fn drop(&mut self) {
        if self.active {
            if let Err(error) = self.freezer.thaw() {
                eprintln!("could not thaw {}: {error:#}", self.freezer.mount());
            }
        }
    }
}

struct Freezer {
    name: String,
    id: String,
}

impl Freezer {
    fn create() -> Result<Self> {
        let id = support::random_hex(4)?;
        let freezer = Self {
            name: format!("{PREFIX}disk-{id}"),
            id,
        };
        let volume = format!("{HOST_ROOT}:/vol:rshared");
        let image = support::registry::hub_image(IMAGE);
        let name = freezer.name.as_str();
        freezer.docker(&[
            "run",
            "-d",
            "--name",
            name,
            "--privileged",
            "-v",
            &volume,
            &image,
            "sleep",
            "infinity",
        ])?;
        let dir = format!("/vol/{}", freezer.id);
        freezer.run(&format!(
            "set -e; mkdir -p {dir}/mnt; truncate -s {SIZE_MIB}M {dir}/disk.img; mkfs.ext4 -q -F {dir}/disk.img; \
             mount -o loop {dir}/disk.img {dir}/mnt; mountpoint -q {dir}/mnt; mkdir {dir}/mnt/data; chmod 0777 {dir}/mnt/data"
        ))?;
        Ok(freezer)
    }

    /// 数据源容器看到的路径：docker 主机上卷里的子目录，避开 ext4 根目录的 `lost+found`（MySQL 初始化要求空目录）。
    fn source(&self) -> String {
        format!("{HOST_ROOT}/{}/mnt/data", self.id)
    }

    fn mount(&self) -> String {
        format!("/vol/{}/mnt", self.id)
    }

    fn thaw(&self) -> Result<()> {
        self.run(&format!("fsfreeze -u {}", self.mount()))
    }

    fn run(&self, script: &str) -> Result<()> {
        self.docker(&["exec", self.name.as_str(), "sh", "-c", script])
    }

    fn docker(&self, args: &[&str]) -> Result<()> {
        ensure!(
            self.name.starts_with(PREFIX) && args.contains(&self.name.as_str()),
            "refusing a docker command that does not target {}",
            self.name
        );
        println!("+ docker {}", args.join(" "));
        let output = Command::new("docker")
            .args(args)
            .output()
            .context("could not run docker")?;
        ensure!(
            output.status.success(),
            "docker {} {} failed with {}: {}",
            args.first().copied().unwrap_or_default(),
            self.name,
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(())
    }
}

impl Drop for Freezer {
    fn drop(&mut self) {
        let dir = format!("/vol/{}", self.id);
        let release =
            format!("fsfreeze -u {dir}/mnt 2>/dev/null; umount {dir}/mnt && rm -rf {dir}");
        if let Err(error) = self.run(&release) {
            eprintln!("could not release {dir} in {}: {error:#}", self.name);
        }
        if let Err(error) = self.docker(&["container", "remove", "-f", self.name.as_str()]) {
            eprintln!("could not remove {}: {error:#}", self.name);
        }
    }
}
