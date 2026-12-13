use std::fmt::{Display, Formatter};

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct ProcessCapabilities: u32 {
        const NONE = 0;
        const PUBLIC_CONNECTIONS = 1 << 0;
        const TASK_EXECUTION = 1 << 1;
        const TASK_SCHEDULING = 1 << 2;
    }
}

/// 进程运行角色（`server.role` / `KXED__SERVER__ROLE`）：
/// `All` 同时承担公网与后台；`Web` 只开公网与管理端口并关闭所有后台 worker；`Worker` 只跑后台与管理端口。
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Deserialize, serde::Serialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ProcessRole {
    #[default]
    All,
    Web,
    Worker,
}

impl ProcessRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Web => "web",
            Self::Worker => "worker",
        }
    }
}

impl Display for ProcessRole {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl ProcessCapabilities {
    pub const ALL: Self = Self::all();

    /// 当前进程是否承担后台工作（Task 消费、Cron 调度、插件 Outbox/Relay/定时器）。
    pub const fn has_background_workers(self) -> bool {
        self.intersects(Self::TASK_EXECUTION.union(Self::TASK_SCHEDULING))
    }
}

impl Display for ProcessCapabilities {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:06x}", self.0)
    }
}
