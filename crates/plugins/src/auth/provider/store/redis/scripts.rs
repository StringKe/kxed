/// 原子 CAS 替换：仅当 `KEYS[1]` 当前值等于 `ARGV[1]` 时覆写为 `ARGV[2]` 并刷新 TTL（秒）。
pub(super) const CAS_REPLACE_SCRIPT: &str = r#"if redis.call("GET", KEYS[1]) == ARGV[1] then redis.call("SET", KEYS[1], ARGV[2], "EX", tonumber(ARGV[3])) return 1 end return 0"#;
