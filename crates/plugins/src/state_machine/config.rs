use crate::state_machine::StateMachinePlugin;
use kxed_core::ConfigSection;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const MIN_HISTORY: usize = 1;
const MAX_HISTORY: usize = 10_000;
const MIN_KEY_PREFIX_BYTES: usize = 1;
const MAX_KEY_PREFIX_BYTES: usize = 128;

/// 状态机内置存储后端类型。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateMachineBackendKind {
    /// 进程内内存后端（默认），适合单进程开发与测试。
    #[default]
    Memory,
    /// 基于 `SeaOrmPlugin` 的关系型数据库后端（支持 `sql` 别名）。
    #[serde(alias = "sql")]
    Database,
    /// 基于 `RedisPlugin` 的 Redis / Valkey 后端（支持 `valkey` 别名）。
    #[serde(alias = "valkey")]
    Redis,
}

/// `[state_machine]` 强类型配置段。
#[non_exhaustive]
#[derive(Clone, Debug, Deserialize, ConfigSection)]
#[config(namespace = "state_machine", owners = [StateMachinePlugin], check = check_config)]
pub struct StateMachineConfig {
    /// 内置存储后端，仅对 `StateMachinePlugin::new()` 生效。
    #[config(default = StateMachineBackendKind::Memory)]
    pub backend: StateMachineBackendKind,

    /// 单次存储适配器操作的超时上限。
    #[serde(with = "kxed_duration")]
    #[config(default = Duration::from_secs(5))]
    pub backend_timeout: Duration,

    /// 内存与 Redis 后端为单个实体保留的最大历史转移条数。
    #[config(default = 256)]
    pub max_history_per_entity: usize,

    /// Redis 后端使用的键名前缀。
    #[config(default = "kxed:sm".to_owned())]
    pub redis_key_prefix: String,
}

fn check_config(config: &StateMachineConfig) -> Result<(), String> {
    if !(Duration::from_millis(1)..=Duration::from_secs(300)).contains(&config.backend_timeout) {
        return Err("backend_timeout must be between 1ms and 5m".to_owned());
    }
    if !(MIN_HISTORY..=MAX_HISTORY).contains(&config.max_history_per_entity) {
        return Err(format!(
            "max_history_per_entity must be between {MIN_HISTORY} and {MAX_HISTORY}"
        ));
    }
    let prefix_len = config.redis_key_prefix.len();
    if !(MIN_KEY_PREFIX_BYTES..=MAX_KEY_PREFIX_BYTES).contains(&prefix_len)
        || config.redis_key_prefix.chars().any(char::is_whitespace)
    {
        return Err(format!(
            "redis_key_prefix must be {MIN_KEY_PREFIX_BYTES}..={MAX_KEY_PREFIX_BYTES} bytes without whitespace"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{StateMachineBackendKind, StateMachineConfig};
    use kxed_core::ConfigLoader;

    #[test]
    fn backend_kind_accepts_valkey_and_sql_aliases() {
        for (value, expected) in [
            ("memory", StateMachineBackendKind::Memory),
            ("redis", StateMachineBackendKind::Redis),
            ("valkey", StateMachineBackendKind::Redis),
            ("database", StateMachineBackendKind::Database),
            ("sql", StateMachineBackendKind::Database),
        ] {
            let loaded = ConfigLoader::testing()
                .with_override("state_machine.backend", value)
                .unwrap()
                .load()
                .unwrap()
                .config::<StateMachineConfig>()
                .unwrap();
            assert_eq!(loaded.backend, expected, "value={value}");
        }
    }
}
