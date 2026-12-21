//! MCP 后台治理模式配置与校验。

use kxed_core::plugin::{PluginError, PluginResult};

/// `search_tools` 默认返回条数。
pub const DEFAULT_SEARCH_LIMIT: usize = 10;
/// `search_tools` 允许请求的最大返回条数。
pub const DEFAULT_MAX_SEARCH_LIMIT: usize = 50;
/// `execute_tools` 单次批量调用允许的最大条目数。
pub const DEFAULT_MAX_EXECUTE_CALLS: usize = 16;

/// MCP 后台治理模式配置：控制搜索返回上限、批量执行上限与高危演练提示策略。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpGovernanceConfig {
    default_search_limit: usize,
    max_search_limit: usize,
    max_execute_calls: usize,
    advise_dry_run_on_high_risk: bool,
}

impl Default for McpGovernanceConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl McpGovernanceConfig {
    /// 创建默认治理配置（默认搜索 10 条、上限 50 条、批量最多 16 条、高危变更建议先 `dry_run`）。
    pub fn new() -> Self {
        Self {
            default_search_limit: DEFAULT_SEARCH_LIMIT,
            max_search_limit: DEFAULT_MAX_SEARCH_LIMIT,
            max_execute_calls: DEFAULT_MAX_EXECUTE_CALLS,
            advise_dry_run_on_high_risk: true,
        }
    }

    value_builders! {
        /// 设置 `search_tools` 未传 `limit` 时的默认返回条数。
        #[must_use]
        with_default_search_limit(limit: usize) => default_search_limit = limit;
        /// 设置 `search_tools` 允许返回的最大条数上限。
        #[must_use]
        with_max_search_limit(limit: usize) => max_search_limit = limit;
        /// 设置 `execute_tools` 单次允许执行的最大批量调用数。
        #[must_use]
        with_max_execute_calls(limit: usize) => max_execute_calls = limit;
        /// 设置是否对 `risk = "high"` 且支持演练的工具在检索结果中输出 `dry_run_recommended` 提示。
        #[must_use]
        with_advise_dry_run_on_high_risk(advise: bool) => advise_dry_run_on_high_risk = advise;
    }

    pub fn default_search_limit(&self) -> usize {
        self.default_search_limit
    }

    pub fn max_search_limit(&self) -> usize {
        self.max_search_limit
    }

    pub fn max_execute_calls(&self) -> usize {
        self.max_execute_calls
    }

    pub fn should_advise_dry_run_on_high_risk(&self) -> bool {
        self.advise_dry_run_on_high_risk
    }

    pub(crate) fn validate(&self) -> PluginResult {
        if self.default_search_limit == 0 {
            return Err(PluginError::config(
                "mcp governance default_search_limit must be greater than 0",
            ));
        }
        if self.max_search_limit < self.default_search_limit {
            return Err(PluginError::config(
                "mcp governance max_search_limit must be >= default_search_limit",
            ));
        }
        if self.max_execute_calls == 0 {
            return Err(PluginError::config(
                "mcp governance max_execute_calls must be greater than 0",
            ));
        }
        Ok(())
    }
}
