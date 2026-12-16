//! 统一的 Redis Lua 脚本执行器（`EVALSHA` 优先，遇 `NOSCRIPT` 自动回退 `EVAL`）。
//! 供 `kxed-runtime` 与 `kxed-plugins` 共享，避免各处重复手写 `OnceCell + script_load + evalsha + NOSCRIPT`。

use fred::error::Error;
use fred::interfaces::LuaInterface;
use fred::types::{FromValue, MultipleKeys, MultipleValues};
use std::sync::OnceLock;

/// 可静态声明的 Redis Lua 脚本：支持预计算 SHA-1 或首次执行时在进程内惰性计算 SHA-1（零网络 `SCRIPT LOAD` 往返）。
pub struct LuaScript {
    lua: &'static str,
    static_sha1: Option<&'static str>,
    computed_sha1: OnceLock<String>,
}

impl LuaScript {
    /// 使用预计算好的 40 位小写十六进制 SHA-1 构造脚本。
    pub const fn new(lua: &'static str, sha1: &'static str) -> Self {
        Self {
            lua,
            static_sha1: Some(sha1),
            computed_sha1: OnceLock::new(),
        }
    }

    /// 仅提供脚本文本（如 `include_str!(...)`），首次使用时在本地计算 SHA-1 并缓存。
    pub const fn from_source(lua: &'static str) -> Self {
        Self {
            lua,
            static_sha1: None,
            computed_sha1: OnceLock::new(),
        }
    }

    /// 返回脚本文本。
    pub const fn source(&self) -> &'static str {
        self.lua
    }

    /// 返回脚本对应的 40 位小写十六进制 SHA-1。
    pub fn sha1(&self) -> &str {
        if let Some(sha1) = self.static_sha1 {
            return sha1;
        }
        self.computed_sha1
            .get_or_init(|| sha1_hex(self.lua.as_bytes()))
            .as_str()
    }

    /// 优先执行 `EVALSHA`，服务端未缓存返回 `NOSCRIPT` 时自动回退 `EVAL`（按 key slot 路由并在目标节点缓存）。
    pub async fn eval<C, R, K, V>(&self, client: &C, keys: K, args: V) -> Result<R, Error>
    where
        C: LuaInterface + Sync,
        R: FromValue,
        K: Into<MultipleKeys> + Send,
        V: TryInto<MultipleValues> + Send,
        V::Error: Into<Error> + Send,
    {
        self.eval_with_sha(client, self.sha1(), keys, args).await
    }

    /// 同 [`Self::eval`]，允许测试传入未缓存的 SHA-1 以验证 `NOSCRIPT` 回退路径。
    pub async fn eval_with_sha<C, R, K, V>(
        &self,
        client: &C,
        sha1: &str,
        keys: K,
        args: V,
    ) -> Result<R, Error>
    where
        C: LuaInterface + Sync,
        R: FromValue,
        K: Into<MultipleKeys> + Send,
        V: TryInto<MultipleValues> + Send,
        V::Error: Into<Error> + Send,
    {
        let started = std::time::Instant::now();
        let keys: MultipleKeys = keys.into();
        let args: MultipleValues = args.try_into().map_err(Into::into)?;
        let res = match client.evalsha(sha1, keys.clone(), args.clone()).await {
            Err(error) if error.details().starts_with("NOSCRIPT") => {
                client.eval(self.lua, keys, args).await
            }
            outcome => outcome,
        };
        kxed_core::debug_trace::record_with(|| {
            let duration_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
            kxed_core::debug_trace::TraceEntry::new(
                "redis",
                "redis.script",
                format!("EVALSHA {sha1}"),
            )
            .with_duration_us(duration_us)
            .with_severity(if res.is_err() {
                kxed_core::debug_trace::TraceSeverity::Error
            } else {
                kxed_core::debug_trace::TraceSeverity::Normal
            })
            .with_field("op", "EVALSHA")
            .with_field("key", sha1)
            .with_field("status", if res.is_ok() { "ok" } else { "error" })
        });
        res
    }

    /// 严格单键执行（`KEYS` 长度恒为 1），100% 兼容 Redis Cluster 无 `CROSSSLOT` 风险。
    pub async fn run<C>(&self, client: &C, key: String, args: Vec<String>) -> Result<i64, Error>
    where
        C: LuaInterface + Sync,
    {
        self.eval(client, vec![key], args).await
    }

    /// 严格单键二进制安全执行：参数经 `fred::types::Value` 传递，允许含任意字节。
    pub async fn run_bytes<C>(
        &self,
        client: &C,
        key: String,
        args: fred::types::Value,
    ) -> Result<i64, Error>
    where
        C: LuaInterface + Sync,
    {
        self.eval(client, vec![key], args).await
    }

    /// 严格单键比对后删除，删除成功返回 `true`。
    pub async fn delete_if_equal<C>(
        &self,
        client: &C,
        key: String,
        expected: &str,
    ) -> Result<bool, Error>
    where
        C: LuaInterface + Sync,
    {
        Ok(self.run(client, key, vec![expected.to_owned()]).await? == 1)
    }
}

/// 仅用于 Redis `EVALSHA` 脚本标识的纯 Rust RFC 3174 SHA-1，不用于密码学安全场景。
fn sha1_hex(input: &[u8]) -> String {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((input.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(input);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut digest = [0u8; 20];
    for (dst, word) in digest
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip([h0, h1, h2, h3, h4])
    {
        *dst = word.to_be_bytes();
    }
    const_hex::encode(digest)
}

#[cfg(test)]
mod tests {
    use super::LuaScript;

    #[test]
    fn from_source_matches_known_redis_lock_script_sha1() {
        let release = LuaScript::from_source(
            r#"if redis.call("GET", KEYS[1]) == ARGV[1] then return redis.call("DEL", KEYS[1]) end return 0"#,
        );
        assert_eq!(release.sha1(), "bb69021340f0876bd55888dfc77dd19b7caf5a78");

        let extend = LuaScript::from_source(
            r#"if redis.call("GET", KEYS[1]) == ARGV[1] then return redis.call("PEXPIRE", KEYS[1], ARGV[2]) end return 0"#,
        );
        assert_eq!(extend.sha1(), "6d27bc457c9df84bca8d716661c4a679a1c7ae35");
    }
}
