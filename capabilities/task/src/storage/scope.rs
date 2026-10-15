use kxed_core::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::fmt::Write as _;

/// Task 存储的数据落在哪里。判据只看配置，不探测文件系统。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskStoreLocality {
    /// 没有配置持久存储，队列与结果只在本进程内存里。
    Memory,
    /// `sqlite::memory:`、`mode=memory` 或空路径的 SQLite。
    SqliteInMemory,
    /// 相对路径的 SQLite 文件，每个进程按自己的工作目录各开一份。
    SqliteRelativePath,
    SqliteAbsolutePath,
    /// PostgreSQL、MySQL、TiDB、Redis 或 Valkey。
    Shared,
    /// 应用经 `with_storage` 传入的 store，框架无法判断。
    CallerDefined,
}

impl TaskStoreLocality {
    /// 多个进程按同一份配置启动时会各自得到一份队列与结果。
    pub fn is_process_local(self) -> bool {
        matches!(
            self,
            Self::Memory | Self::SqliteInMemory | Self::SqliteRelativePath
        )
    }
}

/// N>1 时相对路径 SQLite 或内存库让每个进程各有一份 Task 队列与结果；启动拒绝、warn、gauge 与这份 report 出自同一判据。
#[derive(Clone, Debug)]
pub struct TaskStoreScope {
    locality: TaskStoreLocality,
    topology: ProcessTopology,
}

impl TaskStoreScope {
    pub fn locality(&self) -> TaskStoreLocality {
        self.locality
    }

    /// 本进程是否与其他进程组成集群；运行期被远端成员加入后随之变为 true。
    pub fn is_clustered(&self) -> bool {
        self.topology.is_clustered()
    }

    /// 是否由 `fabric.allow_process_local` 列出 `task_storage` 显式承认按进程分裂。
    pub fn is_acknowledged(&self) -> bool {
        self.topology
            .acknowledges_process_local(ProcessLocalSurface::TaskStorage)
    }

    /// 显式内存模式经 Fabric 路由与 owner 查询跨进程可见，不算降级；只有配置成存储却分裂到每个进程的才算。
    pub fn is_degraded(&self) -> bool {
        splits(self.locality, &self.topology)
    }

    /// 启动时已在集群中的分裂存储由 `check_process_local` 拒绝；这里只覆盖运行期才加入集群的进程，
    /// 正在服务的进程不能因成员变化退出，所以只 warn 并置 `kxed_task_storage_degraded`。
    /// 钩子在 latch 翻转前注册，只能按是否承认判定，不能等集群形成后再问 `allows_process_local`。
    pub fn evaluate(locality: TaskStoreLocality, topology: &ProcessTopology) -> Self {
        if per_process(locality)
            && !topology.acknowledges_process_local(ProcessLocalSurface::TaskStorage)
        {
            topology.when_clustered(warn_degraded);
        }
        Self {
            locality,
            topology: topology.clone(),
        }
    }
}

fn per_process(locality: TaskStoreLocality) -> bool {
    matches!(
        locality,
        TaskStoreLocality::SqliteInMemory | TaskStoreLocality::SqliteRelativePath
    )
}

fn splits(locality: TaskStoreLocality, topology: &ProcessTopology) -> bool {
    per_process(locality) && !topology.allows_process_local(ProcessLocalSurface::TaskStorage)
}

const SPLIT: &str = "the Task storage (tasks.storage.url, or database.url when tasks.storage.url is unset and the Task storage follows the business database) is a relative-path or in-memory SQLite database; every process keeps its own Task queue and results, so a Task submitted on one process is invisible to the others. Point it at a shared PostgreSQL, MySQL, TiDB, Redis or Valkey server (when it follows the business database, change database.url, because .within(..) needs the Task storage on the business database), or set fabric.allow_process_local = [\"task_storage\"] to record that per-process Tasks are intended";

/// 会按进程分裂的存储；启动时已在集群中且未承认的由 TaskPlugin build 经 `check_process_local` 拒绝。
pub(crate) fn process_local_use(locality: TaskStoreLocality) -> Vec<ProcessLocalUse> {
    if per_process(locality) {
        vec![ProcessLocalUse::new(
            ProcessLocalSurface::TaskStorage,
            format!("{SPLIT}."),
        )]
    } else {
        Vec::new()
    }
}

fn warn_degraded() {
    tracing::warn!("tasks: this process joined a cluster but {SPLIT}.");
}

pub(crate) fn render_degraded(output: &mut String, degraded: bool) {
    let name = "kxed_task_storage_degraded";
    let _ = writeln!(
        output,
        "# HELP {name} 1 when this process is clustered and Task storage is a relative-path or in-memory SQLite database without acknowledgement."
    );
    let _ = writeln!(output, "# TYPE {name} gauge");
    let _ = writeln!(output, "{name} {}", u8::from(degraded));
}
