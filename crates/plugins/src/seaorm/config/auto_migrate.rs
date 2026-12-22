use kxed_core::ProcessRole;
use serde::{Deserialize, Serialize};

/// 服务进程启动时的自动迁移策略（`database.auto_migrate`）。
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AutoMigrateMode {
    /// 所有服务角色启动时均执行自动迁移（默认值）。
    #[default]
    All,
    /// 仅 `all` 与 `worker` 角色执行启动迁移，`web` 角色跳过启动 DDL。
    WorkerOnly,
    /// 所有服务进程均跳过启动迁移，由发布流水线 `migrate up` 独占执行。
    Off,
}

impl AutoMigrateMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::WorkerOnly => "worker_only",
            Self::Off => "off",
        }
    }

    /// 给定进程角色在启动阶段是否应执行自动迁移（不影响 `migrate up` 命令）。
    pub const fn should_migrate_on_startup(self, role: ProcessRole) -> bool {
        match self {
            Self::All => true,
            Self::WorkerOnly => !matches!(role, ProcessRole::Web),
            Self::Off => false,
        }
    }
}
