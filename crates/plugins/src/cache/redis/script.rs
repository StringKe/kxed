//! 缓存后端 Lua 脚本定义：复用 `crate::redis::script` 的统一 `LuaScript`、`EVALSHA` + `NOSCRIPT` 回退执行器与分布式锁脚本。

use crate::redis::fred::prelude::Error;
use crate::redis::fred::types::Value;
use crate::redis::script::eval_script;
pub(crate) use crate::redis::script::{
    LuaScript as Script, EXTEND_LOCK_SCRIPT as RENEW, RELEASE_LOCK_SCRIPT as UNLOCK,
};
use crate::redis::RedisPool;

/// 值 key：跳过值前的 9 字节头再比较；不看头里的期限，已到期的值删掉也不改变结论。
pub(crate) const REMOVE_IF_EQUAL: Script = Script {
    lua: r#"local stored = redis.call("GET", KEYS[1]) if stored and string.byte(stored, 1) == 1 and string.sub(stored, 10) == ARGV[1] then return redis.call("DEL", KEYS[1]) end return 0"#,
    sha1: "fb2a07d043b50b8b1b94edfa32d750e8306a5f15",
};

/// 值 key 存在且未到期时，把头里的绝对期限改为 ARGV[2]（Unix 毫秒）并 `PEXPIRE` ARGV[3]，返回 1；ARGV[1] 是当前 Unix 毫秒，头里的期限不晚于它视为已到期。非值 key（计数、缺失）返回 0。读头、改头与续期在一次执行里完成。
pub(crate) const TOUCH: Script = Script {
    lua: r#"local h = redis.call("GETRANGE", KEYS[1], 0, 8) if #h < 9 or string.byte(h, 1) ~= 1 then return 0 end local old = 0 for i = 2, 9 do old = old * 256 + string.byte(h, i) end if old <= tonumber(ARGV[1]) then return 0 end local d = tonumber(ARGV[2]) local b = {} for i = 8, 1, -1 do b[i] = string.char(d % 256) d = math.floor(d / 256) end redis.call("SETRANGE", KEYS[1], 1, table.concat(b)) redis.call("PEXPIRE", KEYS[1], ARGV[3]) return 1"#,
    sha1: "a0d5981e290ec6b405a75b2e26e79dd04d228781",
};

/// 比较并写入：`ARGV[1]` 为期望值（跳过 9 字节头比较），`ARGV[2]` 为编码后新值，`ARGV[3]` 为毫秒 TTL，`ARGV[4]` 为 `1` 要求值存在、为 `0` 要求键不存在或为计数器。
pub(crate) const COMPARE_AND_SWAP: Script = Script {
    lua: r#"local stored = redis.call("GET", KEYS[1]) local ok if ARGV[4] == "1" then ok = stored and string.byte(stored, 1) == 1 and string.sub(stored, 10) == ARGV[1] else ok = (not stored) or string.match(stored, "^-?%d+$") ~= nil end if not ok then return 0 end redis.call("SET", KEYS[1], ARGV[2], "PX", ARGV[3]) return 1"#,
    sha1: "a216f9759922ef4a325b1b32aba2cf0de7e54951",
};

impl Script {
    /// 删除了返回 `true`。
    pub(crate) async fn delete_if_equal(
        &self,
        pool: &RedisPool,
        key: String,
        expected: &str,
    ) -> Result<bool, Error> {
        Ok(self.run(pool, key, vec![expected.to_owned()]).await? == 1)
    }

    /// 二进制安全的参数：值本身可以含任意字节，不能经 `String` 传。
    pub(crate) async fn run_bytes(
        &self,
        pool: &RedisPool,
        key: String,
        args: Value,
    ) -> Result<i64, Error> {
        eval_script(pool, self, vec![key], args).await
    }
}
