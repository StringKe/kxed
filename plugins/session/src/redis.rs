use crate::{LoadedRecord, SessionBackend, SessionKey, StoredRecord};
use futures_util::stream::{BoxStream, StreamExt};
use kxed_plugin_redis::fred::prelude::{ClientLike, Expiration, KeysInterface, SetOptions};
use kxed_plugin_redis::fred::types::config::Options;
use kxed_plugin_redis::fred::types::scan::Scanner;
use kxed_plugin_redis::fred::types::{ClusterHash, CustomCommand};
use kxed_plugin_redis::RedisPool;
use std::time::Duration;
use tower_sessions::session_store::{self, Error};

const KEY_PREFIX: &str = "kxed:session:";
const SCAN_PATTERN: &str = "kxed:session:*";
const SCAN_PAGE: u32 = 1_000;
/// 不落在 `SCAN_PATTERN` 里，`session stat` 不把租约数成 session。
const LEASE_PREFIX: &str = "kxed:session_lease:";
pub(crate) const RELEASE: &str = r#"if redis.call("GET", KEYS[1]) == ARGV[1] then return redis.call("DEL", KEYS[1]) end return 0"#;
/// `RELEASE` 的 SHA-1，由 Redis 用例按 `SCRIPT LOAD` 的返回值核对。
pub(crate) const RELEASE_SHA1: &str = "bb69021340f0876bd55888dfc77dd19b7caf5a78";

/// 经官方 Redis pool 保存 session record。读取用 `GETRANGE` 最多取 `max_bytes + 1` 字节，
/// 超限记录不会整条进入进程内存；record 按 `EXAT` 到期，不按容量淘汰。
#[derive(Clone, Debug)]
pub struct RedisSessionStore {
    pool: RedisPool,
}

impl RedisSessionStore {
    pub fn new(pool: RedisPool) -> Self {
        Self { pool }
    }
}

async fn set(
    client: &(impl KeysInterface + Sync),
    session: SessionKey,
    record: &StoredRecord,
    options: SetOptions,
) -> session_store::Result<bool> {
    let expire = Expiration::EXAT(record.expiry.unix_timestamp());
    let reply = client
        .set::<Option<String>, _, _>(
            key(session),
            record.bytes.as_slice(),
            Some(expire),
            Some(options),
            false,
        )
        .await
        .map_err(backend_error)?;
    Ok(reply.is_some())
}

/// 键名带的是 [`SessionKey`] 摘要，`KEYS`/`SCAN` 或 RDB 备份里拼不出 cookie。
fn key(session: SessionKey) -> String {
    format!("{KEY_PREFIX}{session}")
}

fn backend_error(error: impl std::fmt::Display) -> Error {
    Error::Backend(error.to_string())
}

impl SessionBackend for RedisSessionStore {
    /// 已写入但回复丢失的 NX 被 fred 重发会得到 nil，调用方按 id 冲突换 id 重写，前一条成为无人引用的记录；
    /// 只发一次，断连按不可用返回。
    async fn create(
        &self,
        session: SessionKey,
        record: &StoredRecord,
    ) -> session_store::Result<bool> {
        let once = Options {
            max_attempts: Some(1),
            ..Options::default()
        };
        set(
            &self.pool.with_options(&once),
            session,
            record,
            SetOptions::NX,
        )
        .await
    }

    /// 只覆盖仍存在的 key：logout 删除后，并发请求晚到的保存不能恢复 session。
    async fn save(&self, session: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        set(&self.pool, session, record, SetOptions::XX)
            .await
            .map(|_| ())
    }

    async fn load(
        &self,
        session: SessionKey,
        max_bytes: usize,
    ) -> session_store::Result<LoadedRecord> {
        let bytes = self
            .pool
            .getrange::<Option<Vec<u8>>, _>(key(session), 0, max_bytes)
            .await
            .map_err(backend_error)?;
        Ok(match bytes {
            None => LoadedRecord::Missing,
            Some(bytes) if bytes.is_empty() => LoadedRecord::Missing,
            Some(bytes) if bytes.len() > max_bytes => LoadedRecord::Oversized,
            Some(bytes) => LoadedRecord::Encoded(bytes),
        })
    }

    async fn delete(&self, session: SessionKey) -> session_store::Result<()> {
        self.pool
            .del::<(), _>(key(session))
            .await
            .map_err(backend_error)
    }

    /// 用 `SCAN` 遍历全部 `kxed:session:*` 键：轮数与库里的键总数成正比，大库上要跑很久并占用服务端 CPU，
    /// 只适合运维时偶尔执行。Redis Cluster 按集群状态逐个主节点扫描；扫描期间到期或新建的键可能计入也可能不计入。
    async fn count(&self) -> session_store::Result<Option<u64>> {
        let client = self.pool.next();
        let mut pages: BoxStream<'_, _> = if client.is_clustered() {
            client
                .scan_cluster(SCAN_PATTERN, Some(SCAN_PAGE), None)
                .boxed()
        } else {
            client.scan(SCAN_PATTERN, Some(SCAN_PAGE), None).boxed()
        };
        let mut total = 0_u64;
        while let Some(page) = pages.next().await {
            let mut page = page.map_err(backend_error)?;
            total += page.take_results().map_or(0, |keys| keys.len() as u64);
            Scanner::next(page);
        }
        Ok(Some(total))
    }

    fn supports_lease(&self) -> bool {
        true
    }

    /// `SET NX PX` 只发一次：重发的 NX 会撞上自己刚写的值而误判为已被占用，断连按不可用返回。
    async fn try_lease(
        &self,
        session: SessionKey,
        owner: u128,
        lease_duration: Duration,
    ) -> session_store::Result<bool> {
        let once = Options {
            max_attempts: Some(1),
            ..Options::default()
        };
        let lease_ms = i64::try_from(lease_duration.as_millis())
            .unwrap_or(i64::MAX)
            .max(1);
        let reply = self
            .pool
            .with_options(&once)
            .set::<Option<String>, _, _>(
                lease_key(session),
                owner_text(owner),
                Some(Expiration::PX(lease_ms)),
                Some(SetOptions::NX),
                false,
            )
            .await
            .map_err(backend_error)?;
        Ok(reply.is_some())
    }

    /// 比对 owner 再删要原子执行；先按 SHA-1 发 `EVALSHA`，`NOSCRIPT`（重启、`SCRIPT FLUSH`、Cluster 另一节点）说明脚本没执行，
    /// 改发一次 `EVAL` 并让服务端缓存。两者都按第 3 个参数（键名）选 Cluster 槽位。
    async fn release_lease(&self, session: SessionKey, owner: u128) -> session_store::Result<()> {
        self.release_by(RELEASE_SHA1, session, owner).await
    }
}

impl RedisSessionStore {
    /// 用例把 `sha1` 换成服务端没缓存过的值来走 `NOSCRIPT` 回退，不必清空共享实例上的全局脚本缓存。
    pub(crate) async fn release_by(
        &self,
        sha1: &str,
        session: SessionKey,
        owner: u128,
    ) -> session_store::Result<()> {
        let (key, owner) = (lease_key(session), owner_text(owner));
        match self.release_script("EVALSHA", sha1, &key, &owner).await {
            Err(error) if error.details().starts_with("NOSCRIPT") => {
                self.release_script("EVAL", RELEASE, &key, &owner).await
            }
            sent => sent,
        }
        .map(|_| ())
        .map_err(backend_error)
    }

    async fn release_script(
        &self,
        command: &'static str,
        script: &str,
        key: &str,
        owner: &str,
    ) -> Result<i64, kxed_plugin_redis::fred::error::Error> {
        let command = CustomCommand::new_static(command, ClusterHash::Offset(2), false);
        let args = vec![
            script.to_owned(),
            "1".to_owned(),
            key.to_owned(),
            owner.to_owned(),
        ];
        self.pool.custom::<i64, _>(command, args).await
    }
}

fn lease_key(session: SessionKey) -> String {
    format!("{LEASE_PREFIX}{session}")
}

fn owner_text(owner: u128) -> String {
    format!("{owner:032x}")
}
