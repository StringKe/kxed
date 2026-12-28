//! 缓存后端 Lua 脚本定义：复用 `crate::redis::script` 的统一 `LuaScript`、`EVALSHA` + `NOSCRIPT` 回退执行器与分布式锁脚本。

pub(crate) use crate::redis::script::{
    EXTEND_LOCK_SCRIPT as RENEW, LuaScript as Script, RELEASE_LOCK_SCRIPT as UNLOCK,
};

/// 值 key：跳过值前的 9 字节头再比较；不看头里的期限，已到期的值删掉也不改变结论。
pub(crate) static REMOVE_IF_EQUAL: Script = Script::new(
    r#"local stored = redis.call("GET", KEYS[1]) if stored and string.byte(stored, 1) == 1 and string.sub(stored, 10) == ARGV[1] then return redis.call("DEL", KEYS[1]) end return 0"#,
    "fb2a07d043b50b8b1b94edfa32d750e8306a5f15",
);

/// 单键原子计数：首次写入时 `SET NX PX` 初始化 0 与毫秒 TTL，随后 `INCRBY` 累加并以字符串读回完整 64 位整数（避免 Lua 5.1 双精度截断 `i64::MAX`/`i64::MIN`）。
pub(crate) static INCREMENT: Script = Script::from_source(
    r#"redis.call("SET", KEYS[1], 0, "PX", ARGV[2], "NX") redis.call("INCRBY", KEYS[1], ARGV[1]) return redis.call("GET", KEYS[1])"#,
);

/// 值 key 存在且未到期时，把头里的绝对期限改为 ARGV[2]（Unix 毫秒）并 `PEXPIRE` ARGV[3]，返回 1；ARGV[1] 是当前 Unix 毫秒，头里的期限不晚于它视为已到期。非值 key（计数、缺失）返回 0。读头、改头与续期在一次执行里完成。
pub(crate) static TOUCH: Script = Script::new(
    r#"local h = redis.call("GETRANGE", KEYS[1], 0, 8) if #h < 9 or string.byte(h, 1) ~= 1 then return 0 end local old = 0 for i = 2, 9 do old = old * 256 + string.byte(h, i) end if old <= tonumber(ARGV[1]) then return 0 end local d = tonumber(ARGV[2]) local b = {} for i = 8, 1, -1 do b[i] = string.char(d % 256) d = math.floor(d / 256) end redis.call("SETRANGE", KEYS[1], 1, table.concat(b)) redis.call("PEXPIRE", KEYS[1], ARGV[3]) return 1"#,
    "a0d5981e290ec6b405a75b2e26e79dd04d228781",
);

/// 比较并写入：`ARGV[1]` 为期望值（跳过 9 字节头比较），`ARGV[2]` 为编码后新值，`ARGV[3]` 为毫秒 TTL，`ARGV[4]` 为 `1` 要求值存在、为 `0` 要求键不存在或为计数器。
pub(crate) static COMPARE_AND_SWAP: Script = Script::new(
    r#"local stored = redis.call("GET", KEYS[1]) local ok if ARGV[4] == "1" then ok = stored and string.byte(stored, 1) == 1 and string.sub(stored, 10) == ARGV[1] else ok = (not stored) or string.match(stored, "^-?%d+$") ~= nil end if not ok then return 0 end redis.call("SET", KEYS[1], ARGV[2], "PX", ARGV[3]) return 1"#,
    "a216f9759922ef4a325b1b32aba2cf0de7e54951",
);

/// 原子重建有序集合并可选设置毫秒过期：`ARGV[1]` 为毫秒 TTL（`"0"` 表示不设过期），后续成对为 `score, member`。
pub(crate) static SORTED_REPLACE_ALL: Script = Script::from_source(
    r#"redis.call("DEL", KEYS[1]) local ttl_ms = tonumber(ARGV[1]) local argc = #ARGV if argc > 1 then local chunk = 1000 local i = 2 while i <= argc do local args = {} local j = 0 while i <= argc and j < chunk do j = j + 1 args[j] = ARGV[i] j = j + 1 args[j] = ARGV[i + 1] i = i + 2 end redis.call("ZADD", KEYS[1], unpack(args)) end if ttl_ms and ttl_ms > 0 then redis.call("PEXPIRE", KEYS[1], ttl_ms) end end return 1"#,
);

/// 原子查询有序集合中目标成员前后 `radius` 名：`ARGV[1]` 为成员名，`ARGV[2]` 为半径；成员缺失返回 `nil`，否则返回 `{start_rank_0based, {member, score, ...}}`。
pub(crate) static SORTED_AROUND: Script = Script::from_source(
    r#"local rank = redis.call("ZREVRANK", KEYS[1], ARGV[1]) if not rank then return nil end local radius = tonumber(ARGV[2]) local start = rank - radius if start < 0 then start = 0 end local stop = rank + radius local items = redis.call("ZREVRANGE", KEYS[1], start, stop, "WITHSCORES") return {start, items}"#,
);
