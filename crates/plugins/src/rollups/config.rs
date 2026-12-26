//! `rollups.*`：增量预聚合账本表前缀、刻度周期、重扫钟点、单事务写行上限、防 OOM 拆批上限与写入护栏策略。

use kxed_core::{ConfigError, ConfigSection};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

pub const DEFAULT_TABLE_PREFIX: &str = "kxed_";
pub const MAX_TABLE_PREFIX_BYTES: usize = 32;
pub const DEFAULT_MAX_ROWS_PER_TX: usize = 20_000;
pub const DEFAULT_MAX_RECOMPUTE_BYTES: usize = 64 * 1024 * 1024;
const MIN_RECOMPUTE_BYTES: usize = 4 * 1024;
const MAX_RECOMPUTE_BYTES: usize = 2 * 1024 * 1024 * 1024;
const DAY: Duration = Duration::from_secs(86_400);

/// 来源表写入护栏运行模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RollupsGuardMode {
    /// 关闭写入护栏检查。
    Off,
    /// 记录告警日志与指标，不阻断业务写入（生产默认）。
    #[default]
    Warn,
    /// 直接拦截未刷游标或漏打标的写入并返回错误（开发与测试推荐）。
    Enforce,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct RollupsConfig {
    /// 账本表名前缀（默认 `kxed_`，仅允许 `[a-z0-9_]`）。
    pub table_prefix: String,
    /// 实时刻度间隔（默认 `5m`）。
    #[serde(with = "kxed_duration")]
    pub tick_interval: Duration,
    /// 刻度过后延迟开轮的偏移时长（默认 `15s`，错开多应用峰值）。
    #[serde(with = "kxed_duration")]
    pub offset_duration: Duration,
    /// 每晚自动重扫纠偏的 UTC 小时（`0..=23`，默认 `3`）。
    pub rescan_hour: u8,
    /// 每晚自动重扫覆盖的近 N 天（默认 `9`）。
    pub rescan_days: u32,
    /// 单写事务最多写入的汇总变更行数（默认 `20_000`），超限时自动分批提交且仅末批推进水位线。
    pub max_rows_per_tx: usize,
    /// 单批切片重算估算内存上限（字节，默认 `64 MiB`），超限时自动对半拆批重算。
    pub max_recompute_bytes: usize,
    /// 待重算切片标记的保留时长（默认 `48h`）。
    #[serde(with = "kxed_duration")]
    pub mark_retention: Duration,
    /// 读取待重算切片标记时向水位线前多看的时长（默认 `2m`），覆盖打标后延迟提交的事务。
    #[serde(with = "kxed_duration")]
    pub mark_lookback: Duration,
    /// 快照 GC 保留窗口（TiDB 历史读超此窗口减 2 分钟时自动跳过中间刻度，默认 `10m`）。
    #[serde(with = "kxed_duration")]
    pub gc_lifetime: Duration,
    /// 排期按天重算时的延迟保护时长（默认 `10m`），避免早于写入提交的快照触发重算。
    #[serde(with = "kxed_duration")]
    pub rebuild_delay: Duration,
    /// 单日连续崩溃触发熔断后的暂停时长（默认 `24h`）。
    #[serde(with = "kxed_duration")]
    pub crash_pause_duration: Duration,
    /// 单日连续崩溃熔断阈值（默认 `3`）。
    pub crash_limit: u32,
    /// 写入护栏模式（`off` / `warn` / `enforce`，默认 `warn`）。
    pub write_guard_mode: RollupsGuardMode,
    /// TiDB 后端是否启用 `AS OF TIMESTAMP` 历史快照读（默认 `true`）。
    pub tidb_as_of_enabled: bool,
    /// 服务进程是否启动后台刻度与按天工作循环（默认 `true`）。
    pub scheduler_enabled: bool,
}

kxed_core::config_section!(RollupsConfig, owners = [crate::rollups::RollupsPlugin]);

impl ConfigSection for RollupsConfig {
    const NAMESPACE: &'static str = "rollups";

    fn defaults() -> Value {
        json!({
            "table_prefix": DEFAULT_TABLE_PREFIX,
            "tick_interval": "5m",
            "offset_duration": "15s",
            "rescan_hour": 3,
            "rescan_days": 9,
            "max_rows_per_tx": DEFAULT_MAX_ROWS_PER_TX,
            "max_recompute_bytes": DEFAULT_MAX_RECOMPUTE_BYTES,
            "mark_retention": "48h",
            "mark_lookback": "2m",
            "gc_lifetime": "10m",
            "rebuild_delay": "10m",
            "crash_pause_duration": "24h",
            "crash_limit": 3,
            "write_guard_mode": "warn",
            "tidb_as_of_enabled": true,
            "scheduler_enabled": true,
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let ns = Self::NAMESPACE;
        validate_table_prefix(&self.table_prefix).map_err(|message| ConfigError::Section {
            namespace: ns,
            message,
        })?;
        ConfigError::ensure_range(ns, "rescan_hour", u64::from(self.rescan_hour), 0, 23)?;
        ConfigError::ensure_range(ns, "rescan_days", u64::from(self.rescan_days), 1, 90)?;
        ConfigError::ensure_range(
            ns,
            "max_rows_per_tx",
            self.max_rows_per_tx as u64,
            1,
            200_000,
        )?;
        ConfigError::ensure_range(
            ns,
            "max_recompute_bytes",
            self.max_recompute_bytes as u64,
            MIN_RECOMPUTE_BYTES as u64,
            MAX_RECOMPUTE_BYTES as u64,
        )?;
        ConfigError::ensure_range(ns, "crash_limit", u64::from(self.crash_limit), 1, 100)?;
        let durations = [
            (
                "tick_interval",
                self.tick_interval,
                Duration::from_secs(1),
                Duration::from_secs(3_600),
            ),
            (
                "offset_duration",
                self.offset_duration,
                Duration::ZERO,
                self.tick_interval,
            ),
            (
                "mark_retention",
                self.mark_retention,
                Duration::from_secs(60),
                DAY * 30,
            ),
            (
                "mark_lookback",
                self.mark_lookback,
                Duration::ZERO,
                Duration::from_secs(3_600),
            ),
            (
                "gc_lifetime",
                self.gc_lifetime,
                Duration::from_secs(120),
                DAY * 7,
            ),
            (
                "rebuild_delay",
                self.rebuild_delay,
                Duration::ZERO,
                Duration::from_secs(3_600),
            ),
            (
                "crash_pause_duration",
                self.crash_pause_duration,
                Duration::from_secs(60),
                DAY * 7,
            ),
        ];
        for (name, value, min, max) in durations {
            ConfigError::ensure_duration_range(ns, name, value, min, max)?;
        }
        Ok(())
    }
}

impl Default for RollupsConfig {
    fn default() -> Self {
        Self {
            table_prefix: DEFAULT_TABLE_PREFIX.to_owned(),
            tick_interval: Duration::from_secs(300),
            offset_duration: Duration::from_secs(15),
            rescan_hour: 3,
            rescan_days: 9,
            max_rows_per_tx: DEFAULT_MAX_ROWS_PER_TX,
            max_recompute_bytes: DEFAULT_MAX_RECOMPUTE_BYTES,
            mark_retention: Duration::from_secs(48 * 3_600),
            mark_lookback: Duration::from_secs(120),
            gc_lifetime: Duration::from_secs(600),
            rebuild_delay: Duration::from_secs(600),
            crash_pause_duration: DAY,
            crash_limit: 3,
            write_guard_mode: RollupsGuardMode::Warn,
            tidb_as_of_enabled: true,
            scheduler_enabled: true,
        }
    }
}

/// 校验表前缀仅包含 `[a-z0-9_]` 且非空、长度不超过上限，防止拼接账本表名时出现 SQL 注入。
pub fn validate_table_prefix(prefix: &str) -> Result<(), String> {
    if prefix.is_empty() {
        return Err("table_prefix must not be empty".to_owned());
    }
    if prefix.len() > MAX_TABLE_PREFIX_BYTES {
        return Err(format!(
            "table_prefix exceeds {MAX_TABLE_PREFIX_BYTES} bytes"
        ));
    }
    if !prefix
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
    {
        return Err("table_prefix must start with an ASCII letter".to_owned());
    }
    if !prefix
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return Err(
            "table_prefix may only contain lowercase ASCII letters, digits and `_`".to_owned(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{RollupsConfig, validate_table_prefix};
    use kxed_core::ConfigLoader;

    #[test]
    fn loaded_defaults_match_default_rollups_config() {
        let loaded = ConfigLoader::testing()
            .load()
            .unwrap()
            .config::<RollupsConfig>()
            .unwrap();
        assert_eq!(*loaded, RollupsConfig::default());
    }

    #[test]
    fn mark_lookback_rejects_values_outside_the_allowed_range() {
        for value in ["2h", "1h1s"] {
            let loaded = ConfigLoader::testing()
                .with_override("rollups.mark_lookback", value)
                .unwrap()
                .load()
                .unwrap()
                .config::<RollupsConfig>();
            assert!(loaded.is_err(), "{value} should be rejected");
        }
    }

    #[test]
    fn table_prefix_rejects_unsafe_characters_and_overlong_values() {
        assert!(validate_table_prefix("").is_err());
        assert!(validate_table_prefix("kxed_").is_ok());
        assert!(validate_table_prefix("app_v2_").is_ok());
        assert!(validate_table_prefix("1abc_").is_err());
        assert!(validate_table_prefix("bad;drop").is_err());
        assert!(validate_table_prefix("Upper_").is_err());
        assert!(validate_table_prefix(&"a".repeat(33)).is_err());
    }
}
