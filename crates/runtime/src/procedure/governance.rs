//! Procedure 治理元数据与请求级 `dry_run` / `expected_version` 执行上下文。

use serde::{Deserialize, Serialize};
use std::future::Future;

/// Procedure 的变更风险档位，供 MCP 治理模式与审计策略识别高危操作。
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ProcedureRisk {
    #[default]
    Low,
    Medium,
    High,
}

impl ProcedureRisk {
    /// 与序列化输出一致的小写名称。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// 解析大小写不敏感的风险档位文本。
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }
}

/// 声明在 `#[query]` / `#[mutation]` 上的可选治理元数据。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ProcedureGovernance {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<&'static str>,
    pub risk: ProcedureRisk,
    pub supports_dry_run: bool,
}

impl ProcedureGovernance {
    /// 缺省治理元数据：无分组、低风险、不支持 `dry_run`。
    pub const DEFAULT: Self = Self {
        group: None,
        risk: ProcedureRisk::Low,
        supports_dry_run: false,
    };
}

/// 单次调用携带的治理执行上下文。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CallGovernance {
    pub(crate) dry_run: bool,
    pub(crate) expected_version: Option<i64>,
}

tokio::task_local! {
    static GOVERNANCE: CallGovernance;
}

/// 在当前异步任务作用域内安装调用级治理上下文。
pub(crate) fn within_governance<F: Future>(
    governance: CallGovernance,
    future: F,
) -> impl Future<Output = F::Output> {
    GOVERNANCE.scope(governance, future)
}

/// 读取当前异步任务作用域内的治理上下文；未安装时返回默认值。
pub(crate) fn current() -> CallGovernance {
    GOVERNANCE.try_with(|value| *value).unwrap_or_default()
}

/// 判断当前 Procedure 调用是否处于 `dry_run` 演练预览模式。
pub fn is_dry_run() -> bool {
    current().dry_run
}

/// 读取当前 Procedure 调用透传的乐观锁期望版本号（若调用方提供）。
pub fn expected_version() -> Option<i64> {
    current().expected_version
}
