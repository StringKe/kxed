//! 统一的 Redis/Valkey Lua 脚本执行器（`EVALSHA` 优先，遇 `NOSCRIPT` 自动回退 `EVAL`）。
//! 兼容单机（Standalone）、主备（Master-Replica）、哨兵（Sentinel）与集群（Cluster）：Cluster 下按 `KEYS[1]` 路由并自动跟随 `MOVED`/`ASK`。

use fred::error::{Error, ErrorKind};
use fred::interfaces::LuaInterface;
use fred::types::{FromValue, Key, MultipleKeys, MultipleValues};
use kxed_core::debug_trace::{record_with, TraceEntry, TraceSeverity};
use std::sync::OnceLock;

/// 判断 `MultipleKeys` 中的所有键是否映射到同一个 Redis Cluster 槽位（空键或单键恒返回 `true`）。
pub fn is_same_slot_keys(keys: &MultipleKeys) -> bool {
    keys_slice_share_slot(&keys.clone().inner())
}

fn keys_slice_share_slot(keys: &[Key]) -> bool {
    let Some((first, rest)) = keys.split_first() else {
        return true;
    };
    let expected = fred::util::redis_keyslot(first.as_bytes());
    rest.iter()
        .all(|key| fred::util::redis_keyslot(key.as_bytes()) == expected)
}

fn is_noscript(error: &Error) -> bool {
    error.details().starts_with("NOSCRIPT")
}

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

    /// 优先执行 `EVALSHA`，遇 `NOSCRIPT` 回退 `EVAL`（按 `KEYS[1]` 路由并缓存）。
    /// 多键须同槽：Cluster 跨槽直接返回 `CROSSSLOT`，非 Cluster 在调试构建触发 `debug_assert!`；空键在 Cluster 会随机路由。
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
        let raw_keys: Vec<Key> = keys.into().inner();
        let same_slot = keys_slice_share_slot(&raw_keys);
        let res = if !same_slot && client.is_clustered() {
            Err(Error::new(
                ErrorKind::InvalidArgument,
                "CROSSSLOT Keys in Lua script do not hash to the same Redis Cluster slot",
            ))
        } else {
            debug_assert!(
                same_slot,
                "LuaScript multi-key call passed keys in different Redis Cluster hash slots; ensure all KEYS share one {{hash}} tag"
            );
            let keys = MultipleKeys::from(raw_keys);
            let args: MultipleValues = args.try_into().map_err(Into::into)?;
            match client.evalsha(sha1, keys.clone(), args.clone()).await {
                Err(error) if is_noscript(&error) => client.eval(self.lua, keys, args).await,
                outcome => outcome,
            }
        };
        record_with(|| {
            let us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
            let severity = if res.is_err() {
                TraceSeverity::Error
            } else {
                TraceSeverity::Normal
            };
            TraceEntry::new("redis", "redis.script", format!("EVALSHA {sha1}"))
                .with_duration_us(us)
                .with_severity(severity)
                .with_field("op", "EVALSHA")
                .with_field("key", sha1)
                .with_field("status", if res.is_ok() { "ok" } else { "error" })
        });
        res
    }

    /// 严格单键执行（`KEYS` 长度恒为 1），100% 兼容 Redis Cluster 无 `CROSSSLOT` 风险。
    pub async fn run<C: LuaInterface + Sync>(
        &self,
        client: &C,
        key: String,
        args: Vec<String>,
    ) -> Result<i64, Error> {
        self.eval(client, vec![key], args).await
    }

    /// 严格单键二进制安全执行：参数经 `fred::types::Value` 传递，允许含任意字节。
    pub async fn run_bytes<C: LuaInterface + Sync>(
        &self,
        client: &C,
        key: String,
        args: fred::types::Value,
    ) -> Result<i64, Error> {
        self.eval(client, vec![key], args).await
    }

    /// 严格单键比对后删除，删除成功返回 `true`。
    pub async fn delete_if_equal<C: LuaInterface + Sync>(
        &self,
        client: &C,
        key: String,
        expected: &str,
    ) -> Result<bool, Error> {
        Ok(self.run(client, key, vec![expected.to_owned()]).await? == 1)
    }
}

/// 仅用于 Redis `EVALSHA` 脚本标识的纯 Rust RFC 3174 SHA-1，不用于密码学安全场景。
fn sha1_hex(input: &[u8]) -> String {
    let (mut h0, mut h1, mut h2, mut h3, mut h4) = (
        0x6745_2301u32,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    );
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((input.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(input);
    padded.push(0x80);
    padded.resize(padded.len() + (56usize.wrapping_sub(padded.len()) % 64), 0);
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
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }
    let mut digest = [0u8; 20];
    let chunks = digest.as_chunks_mut::<4>().0;
    for (dst, w) in chunks.iter_mut().zip([h0, h1, h2, h3, h4]) {
        *dst = w.to_be_bytes();
    }
    const_hex::encode(digest)
}

#[cfg(test)]
mod tests {
    use super::{is_noscript, is_same_slot_keys, LuaScript};
    use fred::error::{Error, ErrorKind};
    use fred::prelude::{Builder, ClientLike, Config};
    use fred::types::MultipleKeys;

    #[test]
    fn sha1_slot_and_noscript_helpers_match_redis_rules() {
        let release = LuaScript::from_source(
            r#"if redis.call("GET", KEYS[1]) == ARGV[1] then return redis.call("DEL", KEYS[1]) end return 0"#,
        );
        let extend = LuaScript::from_source(
            r#"if redis.call("GET", KEYS[1]) == ARGV[1] then return redis.call("PEXPIRE", KEYS[1], ARGV[2]) end return 0"#,
        );
        assert_eq!(release.sha1(), "bb69021340f0876bd55888dfc77dd19b7caf5a78");
        assert_eq!(extend.sha1(), "6d27bc457c9df84bca8d716661c4a679a1c7ae35");
        assert!(is_same_slot_keys(&MultipleKeys::new()));
        assert!(is_same_slot_keys(&MultipleKeys::from("only-key")));
        assert!(is_same_slot_keys(&MultipleKeys::from(vec![
            "k:{1}:a", "k:{1}:b"
        ])));
        assert!(!is_same_slot_keys(&MultipleKeys::from(vec![
            "k:{1}:a", "k:{2}:b"
        ])));
        assert!(!is_same_slot_keys(&MultipleKeys::from(vec![
            "foo{}{t}:a",
            "foo{}{t}:b"
        ])));
        assert!(is_noscript(&Error::new(
            ErrorKind::Unknown,
            "NOSCRIPT missing"
        )));
        assert!(!is_noscript(&Error::new(
            ErrorKind::Unknown,
            "CROSSSLOT mismatch"
        )));
    }

    #[tokio::test]
    async fn cluster_rejects_cross_slot_and_evalsha_falls_back_on_noscript() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        use std::sync::Arc;
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        use tokio::net::TcpListener;

        let script = LuaScript::from_source("return 42");
        let cluster =
            Builder::from_config(Config::from_url("redis-cluster://127.0.0.1:30001").unwrap())
                .build()
                .unwrap();
        let err = script
            .eval::<_, i64, _, _>(&cluster, vec!["k:{a}:1", "k:{b}:2"], Vec::<String>::new())
            .await
            .unwrap_err();
        assert_eq!(*err.kind(), ErrorKind::InvalidArgument);
        assert!(err.details().starts_with("CROSSSLOT"), "{err}");

        let calls = Arc::new((AtomicUsize::new(0), AtomicUsize::new(0)));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("redis://{}", listener.local_addr().unwrap());
        let counts = Arc::clone(&calls);
        let server = tokio::spawn(async move {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let (read, mut write) = stream.into_split();
            let mut reader = BufReader::new(read);
            let mut line = String::new();
            while {
                line.clear();
                reader.read_line(&mut line).await.unwrap_or(0) > 0
            } {
                let Ok(n) = line.trim_end().trim_start_matches('*').parse::<usize>() else {
                    break;
                };
                let mut cmd = String::new();
                for i in 0..n {
                    line.clear();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let len: usize = line.trim_end().trim_start_matches('$').parse().unwrap();
                    let mut buf = vec![0u8; len + 2];
                    reader.read_exact(&mut buf).await.unwrap();
                    if i == 0 {
                        cmd = String::from_utf8_lossy(&buf[..len]).to_ascii_uppercase();
                    }
                }
                let reply: &[u8] = match cmd.as_str() {
                    "PING" => b"+PONG\r\n",
                    "QUIT" => {
                        let _ = write.write_all(b"+OK\r\n").await;
                        break;
                    }
                    "EVALSHA" if counts.0.fetch_add(1, SeqCst) == 0 => b"-NOSCRIPT missing\r\n",
                    "EVALSHA" => b":42\r\n",
                    "EVAL" => {
                        counts.1.fetch_add(1, SeqCst);
                        b":42\r\n"
                    }
                    _ => b"+OK\r\n",
                };
                if write.write_all(reply).await.is_err() {
                    break;
                }
            }
        });

        let client = Builder::from_config(Config::from_url(&url).unwrap())
            .build()
            .unwrap();
        client.init().await.unwrap();
        let keys = vec!["kxed:{same}:a", "kxed:{same}:b"];
        let first: i64 = script
            .eval(&client, keys.clone(), Vec::<String>::new())
            .await
            .unwrap();
        let second: i64 = script
            .eval(&client, keys, Vec::<String>::new())
            .await
            .unwrap();
        assert_eq!(
            (first, second, calls.0.load(SeqCst), calls.1.load(SeqCst)),
            (42, 42, 2, 1)
        );
        let _ = client.quit().await;
        server.abort();
    }
}
