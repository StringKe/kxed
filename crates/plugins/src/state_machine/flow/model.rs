use crate::state_machine::{EventKey, StateKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 单个步骤的执行状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
}

/// 步骤对外部世界的副作用类型，决定能否自动重试。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepEffect {
    /// 只读，可自动重试。
    ReadOnly,
    /// 写外部资源但重复执行结果相同，可自动重试。
    Idempotent,
    /// 写外部资源且不保证幂等，失败后停住，人工确认后才续跑。
    ExternalWrite,
}

impl StepEffect {
    /// 失败或执行者丢失后是否允许框架自动再执行。
    pub fn can_auto_retry(self) -> bool {
        !matches!(self, Self::ExternalWrite)
    }
}

/// 一个步骤的持久化记录；扇出步骤展开后每个目标的每个子步骤各占一条。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepRecord {
    /// 记录标识：顶层步骤等于步骤名，子步骤为 `<扇出步骤>/<目标>/<子步骤>`。
    pub id: String,
    /// 定义里的步骤名。
    pub step: String,
    /// 扇出展开出的目标；顶层步骤为空。
    pub target: Option<String>,
    pub effect: StepEffect,
    pub status: StepStatus,
    /// 累计执行次数，含续跑和自动重试。
    pub attempts: u32,
    /// 本轮续跑起已消耗的自动重试额度，人工续跑时清零。
    pub budget_used: u32,
    pub input: Value,
    pub output: Value,
    pub error: Option<String>,
    pub started_at_unix_ms: Option<i64>,
    pub finished_at_unix_ms: Option<i64>,
}

/// 当前执行者持有的租约。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lease {
    pub owner: String,
    pub until_unix_ms: i64,
}

/// 状态机实例携带的持久化数据：发布输入与全部步骤记录。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlowData {
    pub input: Value,
    pub steps: Vec<StepRecord>,
    pub lease: Option<Lease>,
    pub cancel_requested: bool,
    pub error: Option<String>,
}

/// 一次流程运行的整体状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// 已创建，尚无执行者。
    Pending,
    /// 有执行者持有租约。
    Running,
    /// 停在某一步，等待人工确认后续跑或取消。
    Failed,
    Succeeded,
    Cancelled,
}

impl RunStatus {
    /// 是否已终结，终结后不再接受执行。
    pub fn is_finished(self) -> bool {
        matches!(self, Self::Succeeded | Self::Cancelled)
    }
}

impl StateKey for RunStatus {
    fn as_str(&self) -> &str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Failed => "failed",
            Self::Succeeded => "succeeded",
            Self::Cancelled => "cancelled",
        }
    }

    fn from_str(raw: &str) -> Option<Self> {
        match raw {
            "pending" => Some(Self::Pending),
            "running" => Some(Self::Running),
            "failed" => Some(Self::Failed),
            "succeeded" => Some(Self::Succeeded),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum FlowEvent {
    Claim,
    Takeover,
    ExpireFail,
    Progress,
    Heartbeat,
    Fail,
    Succeed,
    Resume,
    RequestCancel,
    Cancel,
    FinishCancel,
}

impl EventKey for FlowEvent {
    fn as_str(&self) -> &str {
        match self {
            Self::Claim => "claim",
            Self::Takeover => "takeover",
            Self::ExpireFail => "expire_fail",
            Self::Progress => "progress",
            Self::Heartbeat => "heartbeat",
            Self::Fail => "fail",
            Self::Succeed => "succeed",
            Self::Resume => "resume",
            Self::RequestCancel => "request_cancel",
            Self::Cancel => "cancel",
            Self::FinishCancel => "finish_cancel",
        }
    }

    fn from_str(raw: &str) -> Option<Self> {
        [
            Self::Claim,
            Self::Takeover,
            Self::ExpireFail,
            Self::Progress,
            Self::Heartbeat,
            Self::Fail,
            Self::Succeed,
            Self::Resume,
            Self::RequestCancel,
            Self::Cancel,
            Self::FinishCancel,
        ]
        .into_iter()
        .find(|event| event.as_str() == raw)
    }
}

/// 面向后台与接口的只读视图。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlowSnapshot {
    pub flow: String,
    pub run_id: String,
    pub status: RunStatus,
    pub version: u64,
    pub input: Value,
    pub steps: Vec<StepRecord>,
    pub cancel_requested: bool,
    pub error: Option<String>,
    /// 当前持有租约的执行者，供后台判断是否有人在跑。
    pub lease_owner: Option<String>,
    pub lease_until_unix_ms: Option<i64>,
    pub created_at_unix_ms: i64,
    pub updated_at_unix_ms: i64,
}

impl FlowSnapshot {
    /// 第一个未成功的步骤，即续跑将从这里开始。
    pub fn current_step(&self) -> Option<&StepRecord> {
        self.steps
            .iter()
            .find(|step| step.status != StepStatus::Succeeded)
    }
}
