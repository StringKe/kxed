//! 写满的对象：SQLite 文件所在的本机专用卷，或数据目录挂在限容量 tmpfs 上的本轮专用数据源容器；容器沿用 C4 的 `kxed-c4-` 容器并挂载 tmpfs 数据卷，填满与释放都在容器里以 root 执行，主机不需要 root。

use super::volume::Volume;
use crate::db_outage::docker::{
    Container, DataVolume, Kind, Mount, Placement, TikvCluster, TIKV_DATA, TIKV_RESERVE_MIB,
};
use anyhow::{bail, Result};
use std::time::Duration;

pub const NAMES: [&str; 7] = [
    "sqlite",
    "pg",
    "mysql",
    "mysql-binlog",
    "tidb",
    "redis",
    "valkey",
];

const FILLER: &str = "kxed-disk-full-filler";

/// 写满后写入的两种形态：立即返回错误，或者服务器让写入等空间、由 admission 期限截断。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Immediate,
    /// 开 binlog 的 MySQL 等空间每 60s 重试一次；TiKV 磁盘保护拒写后 TiDB 按退避重试约 80s 才报错。
    Blocking,
}

impl Form {
    /// 立即报错远小于 admission 期限；阻塞形态由 admission 期限截断，再留 3s 余量。
    pub fn reject_bound(self) -> Duration {
        match self {
            Self::Immediate => Duration::from_secs(2),
            Self::Blocking => super::node::ADMISSION + Duration::from_secs(3),
        }
    }

    /// 已有空间可能先吸收若干次提交（本机 TiKV 判满前吸收约 55s），阻塞形态每次失败还要等满 admission 期限。
    pub fn reject_window(self) -> Duration {
        match self {
            Self::Immediate => Duration::from_secs(30),
            Self::Blocking => Duration::from_secs(120),
        }
    }

    /// 释放空间后 MySQL 最长 60s 才重试 binlog 写入；TiKV 解除拒写后 TiDB 还在退避，本机两者都约 45s 恢复。
    pub fn recovery_window(self) -> Duration {
        match self {
            Self::Immediate => Duration::from_secs(20),
            Self::Blocking => Duration::from_secs(90),
        }
    }
}

pub enum Disk {
    Local(Volume),
    Container(Container),
    Tidb(TikvCluster),
}

impl Disk {
    pub fn create(name: &str) -> Result<(Self, Form)> {
        let (kind, size_mib, binlog) = match name {
            "sqlite" => return Ok((Self::Local(Volume::create()?), Form::Immediate)),
            // TiKV 启动后约占 154 MiB。
            "tidb" => {
                let tikv = Mount::Tmpfs(DataVolume {
                    size_mib: 512,
                    binlog: false,
                });
                let cluster = TikvCluster::start(&Placement::from_env()?, &tikv)?;
                return Ok((Self::Tidb(cluster), Form::Blocking));
            }
            // PostgreSQL initdb 约占 46 MiB，MySQL 8.4 的系统表空间与 redo 约占 210 MiB。
            "pg" => (Kind::Postgres, 128, false),
            "mysql" => (Kind::Mysql, 512, false),
            "mysql-binlog" => (Kind::Mysql, 512, true),
            "redis" => (Kind::Redis, 16, false),
            "valkey" => (Kind::Valkey, 16, false),
            other => bail!(
                "unknown disk-full backend {other}; expected one of {}",
                NAMES.join(", ")
            ),
        };
        let volume = DataVolume { size_mib, binlog };
        let placement = Placement::from_env()?;
        let form = if binlog {
            Form::Blocking
        } else {
            Form::Immediate
        };
        let container = Container::start_with(kind, &placement, Some(Mount::Tmpfs(volume)))?;
        Ok((Self::Container(container), form))
    }

    pub fn storage_url(&self) -> String {
        match self {
            Self::Local(volume) => format!(
                "sqlite://{}?mode=rwc",
                volume.dir().join("tasks.sqlite").display()
            ),
            Self::Container(container) => container.url(),
            Self::Tidb(cluster) => cluster.tidb.url(),
        }
    }

    /// 以 1 MiB、4 KiB、1 字节递减写入，再写 1 字节也失败才算满；TiDB 见 `fill_below_reserve`。
    pub fn fill(&self) -> Result<()> {
        match self {
            Self::Local(volume) => volume.fill(),
            Self::Container(container) => fill(container, container.kind.data_dir()),
            Self::Tidb(cluster) => fill_below_reserve(&cluster.tikv),
        }
    }

    pub fn free(&self) -> Result<()> {
        match self {
            Self::Local(volume) => volume.free(),
            Self::Container(container) => free(container, container.kind.data_dir()),
            Self::Tidb(cluster) => free(&cluster.tikv, TIKV_DATA),
        }
    }

    /// 失败时附在进程日志后面，说明数据源一侧看到了什么。
    pub fn server_log(&self) -> Option<String> {
        match self {
            Self::Local(_) => None,
            Self::Container(container) => Some(container.log_tail()),
            Self::Tidb(cluster) => Some(cluster.log_tail()),
        }
    }
}

fn fill(container: &Container, dir: &str) -> Result<()> {
    container.exec_root(&format!(
        "cd {dir} && for bs in 1M 4k 1; do dd if=/dev/zero of={FILLER}-$bs bs=$bs 2>/dev/null; done; \
         if printf x >> {FILLER}-probe 2>/dev/null; then echo '{dir} still has space'; exit 1; fi"
    ))
}

/// TiKV 的卷只填到剩余空间低于 `reserve-space`，由它的磁盘保护拒绝写入；填到零字节时 raft engine 写不进而进程退出，那是停机不是写满。
fn fill_below_reserve(tikv: &Container) -> Result<()> {
    let (dir, leave) = (TIKV_DATA, TIKV_RESERVE_MIB / 2);
    tikv.exec_root(&format!(
        "set -- $(df -Pk {dir} | tail -n 1); count=$(( $4 / 1024 - {leave} )); \
         dd if=/dev/zero of={dir}/{FILLER}-1M bs=1M count=$count 2>/dev/null; \
         set -- $(df -Pk {dir} | tail -n 1); if [ $(( $4 / 1024 )) -ge {TIKV_RESERVE_MIB} ]; then echo \"{dir} still has $4 KiB\"; exit 1; fi"
    ))
}

fn free(container: &Container, dir: &str) -> Result<()> {
    container.exec_root(&format!("rm -f {dir}/{FILLER}-*"))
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
