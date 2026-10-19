//! 比较后删除的 Lua 脚本先按 SHA-1 发 `EVALSHA`，只传 key 与参数；服务端没有缓存这段脚本（重启、`SCRIPT FLUSH`、
//! Cluster 里另一个节点）时回 `NOSCRIPT`，改发一次 `EVAL`，服务端随之缓存，之后又走 `EVALSHA`。

use kxed_plugin_redis::fred::prelude::{Error, LuaInterface};
use kxed_plugin_redis::RedisPool;

pub(crate) struct Script {
    pub(crate) lua: &'static str,
    pub(crate) sha1: &'static str,
}

/// 值 key：跳过值前的 9 字节头再比较；不看头里的期限，已到期的值删掉也不改变结论。
pub(crate) const REMOVE_IF_EQUAL: Script = Script {
    lua: r#"local stored = redis.call("GET", KEYS[1]) if stored and string.byte(stored, 1) == 1 and string.sub(stored, 10) == ARGV[1] then return redis.call("DEL", KEYS[1]) end return 0"#,
    sha1: "fb2a07d043b50b8b1b94edfa32d750e8306a5f15",
};

/// 锁 key 上只存持有者令牌，令牌相同才删。
pub(crate) const UNLOCK: Script = Script {
    lua: r#"if redis.call("GET", KEYS[1]) == ARGV[1] then return redis.call("DEL", KEYS[1]) end return 0"#,
    sha1: "bb69021340f0876bd55888dfc77dd19b7caf5a78",
};

impl Script {
    /// 删除了返回 `true`。
    pub(crate) async fn delete_if_equal(
        &self,
        pool: &RedisPool,
        key: String,
        expected: &str,
    ) -> Result<bool, Error> {
        let args = vec![expected.to_owned()];
        let removed: i64 = match pool
            .evalsha(self.sha1, vec![key.clone()], args.clone())
            .await
        {
            Err(error) if error.details().starts_with("NOSCRIPT") => {
                pool.eval(self.lua, vec![key], args).await?
            }
            sent => sent?,
        };
        Ok(removed == 1)
    }
}
