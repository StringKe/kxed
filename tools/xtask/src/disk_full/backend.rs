//! 写满的对象：SQLite 文件所在的本机专用卷，或数据目录挂在限容量 tmpfs 上的本轮专用数据源容器。
//! 容器沿用 C4 的 `kxed-c4-` 容器，只多一个 tmpfs 数据卷，填满与释放都在容器里以 root 执行，主机不需要 root。

use super::volume::Volume;
use crate::db_outage::docker::{Container, DataVolume, Kind, Placement};
use anyhow::{bail, Result};

/// TiDB unistore 启动时预分配约 256 MiB 的 value log，卷满后小写入仍落在预分配空间里，构造不出写满错误，因此不在这里。
pub const NAMES: [&str; 5] = ["sqlite", "pg", "mysql", "redis", "valkey"];

const FILLER: &str = "kxed-disk-full-filler";

pub enum Disk {
    Local(Volume),
    Container(Container),
}

impl Disk {
    pub fn create(name: &str) -> Result<Self> {
        let (kind, size_mib) = match name {
            "sqlite" => return Ok(Self::Local(Volume::create()?)),
            // PostgreSQL initdb 约占 46 MiB，MySQL 8.4 的系统表空间与 redo 约占 210 MiB。
            "pg" => (Kind::Postgres, 128),
            "mysql" => (Kind::Mysql, 512),
            "redis" => (Kind::Redis, 16),
            "valkey" => (Kind::Valkey, 16),
            other => bail!(
                "unknown disk-full backend {other}; expected one of {}",
                NAMES.join(", ")
            ),
        };
        let volume = DataVolume { size_mib };
        let placement = Placement::from_env()?;
        Container::start_with(kind, &placement, Some(volume)).map(Self::Container)
    }

    pub fn storage_url(&self) -> String {
        match self {
            Self::Local(volume) => format!(
                "sqlite://{}?mode=rwc",
                volume.dir().join("tasks.sqlite").display()
            ),
            Self::Container(container) => container.url(),
        }
    }

    /// 以 1 MiB、4 KiB、1 字节递减写入，再写 1 字节也失败才算满。
    pub fn fill(&self) -> Result<()> {
        match self {
            Self::Local(volume) => volume.fill(),
            Self::Container(container) => {
                let dir = container.kind.data_dir();
                container.exec_root(&format!(
                    "cd {dir} && for bs in 1M 4k 1; do dd if=/dev/zero of={FILLER}-$bs bs=$bs 2>/dev/null; done; \
                     if printf x >> {FILLER}-probe 2>/dev/null; then echo '{dir} still has space'; exit 1; fi"
                ))
            }
        }
    }

    pub fn free(&self) -> Result<()> {
        match self {
            Self::Local(volume) => volume.free(),
            Self::Container(container) => {
                let dir = container.kind.data_dir();
                container.exec_root(&format!("rm -f {dir}/{FILLER}-*"))
            }
        }
    }

    /// 失败时附在进程日志后面，说明数据源一侧看到了什么。
    pub fn server_log(&self) -> Option<String> {
        match self {
            Self::Local(_) => None,
            Self::Container(container) => Some(container.log_tail()),
        }
    }
}

pub fn validate(names: &[String]) -> Result<()> {
    for name in names {
        if !NAMES.contains(&name.as_str()) {
            bail!(
                "unknown disk-full backend {name}; expected one of {}",
                NAMES.join(", ")
            );
        }
    }
    Ok(())
}
