use serde::Deserialize;

/// TiDB 专用命名连接池的会话预设配置（`database.connections.<name>.tidb_session_preset`）。
/// 启用后在建连与重连时设置并读回校验 `READ COMMITTED` 与 `tidb_pessimistic_txn_fair_locking = OFF`；不改任何库全局变量，默认关闭。
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct TiDbSessionPresetConfig {
    /// 是否为该命名连接池启用 TiDB 会话预设；默认 `false`。
    #[serde(default)]
    pub enabled: bool,
    /// 设置或读回校验失败时的处置策略；默认 `reject`（明确拒绝该连接入池）。
    #[serde(default)]
    pub on_failure: TiDbSessionPresetFailurePolicy,
}

/// TiDB 命名连接池会话预设设置或读回校验失败时的处置策略。
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TiDbSessionPresetFailurePolicy {
    /// 明确拒绝该连接入池（建连返回错误并丢弃连接，不回池）。
    #[default]
    Reject,
    /// 记录告警并将该连接池退回逐笔设置（每笔事务自行设置隔离级别与关闭/恢复公平锁）。
    Fallback,
}
