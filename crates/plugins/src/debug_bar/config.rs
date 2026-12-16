//! `[debug_bar]` 配置段与 fail-closed 参数校验。

use kxed_core::debug_trace::{DebugTraceLimits, TraceThresholds};
use kxed_core::{ConfigError, ConfigSection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

/// 进程内环形缓冲条数硬上限（按每条最坏 256 KiB 计上限约 512 MiB）。
pub const MAX_TRACES: usize = 2000;
const MAX_BYTES_LIMIT: usize = 2 * 1024 * 1024;
const MAX_SPANS_LIMIT: usize = 4096;
const MAX_ENTRIES_LIMIT: usize = 2048;

/// 调试条的会话激活模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DebugBarActivation {
    /// 即使全局开启，也需受权查看者显式激活签名 `HttpOnly` Cookie 才采集与注入。
    #[default]
    Cookie,
    /// 对全部通过权限校验的请求直接采集与注入（适合本地开发环境）。
    Always,
}

#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct DebugBarConfig {
    /// 全局总开关，默认 `false`（关闭态零开销、不挂中间件、不暴露路由）。
    pub enabled: bool,
    /// 调试端点与同源前端资产挂载前缀，默认 `"/_debug"`。
    pub endpoint: String,
    /// 激活模式：`"cookie"`（默认）或 `"always"`。
    pub activation: DebugBarActivation,
    /// 仅限 `local` / `dev` 环境显式允许未登录调试；非开发环境设为 `true` 拒绝启动。
    pub allow_anonymous_in_dev: bool,
    /// 仅非生产环境且显式设为 `true` 时记录经脱敏后的 SQL 绑定参数。
    pub record_sql_params: bool,
    /// 全局内存环形缓冲最大保留条数（1..=2000）。
    pub max_traces: usize,
    /// 单条 trace 序列化估算字节上限（默认 256 KiB）。
    pub max_bytes_per_trace: usize,
    /// 单条 trace 最多采集的 Span 数量（默认 512）。
    pub max_spans: usize,
    /// 单条 trace 每个面板最多采集的事件数（默认 256）。
    pub max_entries_per_panel: usize,
    /// 单条 trace 在内存缓冲中的存活时长（默认 `"10m"`）。
    #[serde(with = "kxed_duration")]
    pub ttl: Duration,
    /// 慢 SQL 预警阈值（默认 `"50ms"`）。
    #[serde(with = "kxed_duration")]
    pub slow_sql: Duration,
    /// 同模板 SQL 重复次数预警阈值（默认 3，触发 N+1 提示）。
    pub duplicate_sql_threshold: usize,
    /// HTML 响应体积预警阈值字节数（默认 256 KiB）。
    pub large_html_bytes: usize,
}

kxed_core::config_section!(DebugBarConfig, owners = [crate::debug_bar::DebugBarPlugin]);

impl ConfigSection for DebugBarConfig {
    const NAMESPACE: &'static str = "debug_bar";

    fn defaults() -> Value {
        json!({
            "enabled": false,
            "endpoint": "/_debug",
            "activation": "cookie",
            "allow_anonymous_in_dev": false,
            "record_sql_params": false,
            "max_traces": 200,
            "max_bytes_per_trace": 262_144,
            "max_spans": 512,
            "max_entries_per_panel": 256,
            "ttl": "10m",
            "slow_sql": "50ms",
            "duplicate_sql_threshold": 3,
            "large_html_bytes": 262_144
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let ep = self.endpoint.trim();
        if !ep.starts_with('/') || ep.len() < 2 || ep.ends_with('/') || ep.contains(' ') {
            return Err(section_err(
                "endpoint must start with '/', not end with '/', and contain no spaces",
            ));
        }
        if !(1..=MAX_TRACES).contains(&self.max_traces) {
            return Err(section_err(format!(
                "max_traces must be between 1 and {MAX_TRACES}"
            )));
        }
        if !(4096..=MAX_BYTES_LIMIT).contains(&self.max_bytes_per_trace) {
            return Err(section_err(format!(
                "max_bytes_per_trace must be between 4096 and {MAX_BYTES_LIMIT}"
            )));
        }
        if !(1..=MAX_SPANS_LIMIT).contains(&self.max_spans) {
            return Err(section_err(format!(
                "max_spans must be between 1 and {MAX_SPANS_LIMIT}"
            )));
        }
        if !(1..=MAX_ENTRIES_LIMIT).contains(&self.max_entries_per_panel) {
            return Err(section_err(format!(
                "max_entries_per_panel must be between 1 and {MAX_ENTRIES_LIMIT}"
            )));
        }
        if self.ttl.is_zero() {
            return Err(section_err("ttl must be greater than zero"));
        }
        if self.duplicate_sql_threshold < 2 {
            return Err(section_err("duplicate_sql_threshold must be at least 2"));
        }
        Ok(())
    }
}

impl DebugBarConfig {
    pub fn limits(&self) -> DebugTraceLimits {
        DebugTraceLimits {
            max_spans: self.max_spans,
            max_entries_per_panel: self.max_entries_per_panel,
            max_logs: 128,
            max_bytes: self.max_bytes_per_trace,
        }
    }

    pub fn thresholds(&self, is_dev: bool) -> TraceThresholds {
        TraceThresholds {
            slow_sql_ms: u64::try_from(self.slow_sql.as_millis()).unwrap_or(u64::MAX),
            duplicate_sql_threshold: self.duplicate_sql_threshold,
            large_html_bytes: self.large_html_bytes,
            record_sql_params: is_dev && self.record_sql_params,
        }
    }
}

fn section_err(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: DebugBarConfig::NAMESPACE,
        message: message.into(),
    }
}
