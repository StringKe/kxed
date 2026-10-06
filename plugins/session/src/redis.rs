use crate::{LoadedRecord, SessionBackend, StoredRecord};
use kxed_plugin_redis::fred::prelude::{ClientLike, Expiration, KeysInterface, SetOptions};
use kxed_plugin_redis::fred::types::config::Options;
use kxed_plugin_redis::RedisPool;
use tower_sessions::session::Id;
use tower_sessions::session_store::{self, Error};

const KEY_PREFIX: &str = "kxed:session:";

/// 经官方 Redis pool 保存 session record。读取用 `GETRANGE` 最多取 `max_bytes + 1` 字节，
/// 超限记录不会整条进入进程内存；record 按 `EXAT` 到期，不按容量淘汰。
#[derive(Clone, Debug)]
pub struct RedisStore {
    pool: RedisPool,
}

impl RedisStore {
    pub fn new(pool: RedisPool) -> Self {
        Self { pool }
    }
}

async fn set(
    client: &(impl KeysInterface + Sync),
    id: &Id,
    record: &StoredRecord,
    options: SetOptions,
) -> session_store::Result<bool> {
    let expire = Expiration::EXAT(record.expiry.unix_timestamp());
    let reply = client
        .set::<Option<String>, _, _>(
            key(id),
            record.bytes.as_slice(),
            Some(expire),
            Some(options),
            false,
        )
        .await
        .map_err(backend_error)?;
    Ok(reply.is_some())
}

fn key(id: &Id) -> String {
    format!("{KEY_PREFIX}{id}")
}

fn backend_error(error: impl std::fmt::Display) -> Error {
    Error::Backend(error.to_string())
}

#[async_trait::async_trait]
impl SessionBackend for RedisStore {
    /// 已写入但回复丢失的 NX 被 fred 重发会得到 nil，调用方按 id 冲突换 id 重写，前一条成为无人引用的记录；
    /// 只发一次，断连按不可用返回。
    async fn create(&self, id: &Id, record: &StoredRecord) -> session_store::Result<bool> {
        let once = Options {
            max_attempts: Some(1),
            ..Options::default()
        };
        set(&self.pool.with_options(&once), id, record, SetOptions::NX).await
    }

    /// 只覆盖仍存在的 key：logout 删除后，并发请求晚到的保存不能恢复 session。
    async fn save(&self, id: &Id, record: &StoredRecord) -> session_store::Result<()> {
        set(&self.pool, id, record, SetOptions::XX)
            .await
            .map(|_| ())
    }

    async fn load(&self, id: &Id, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        let bytes = self
            .pool
            .getrange::<Option<Vec<u8>>, _>(key(id), 0, max_bytes)
            .await
            .map_err(backend_error)?;
        Ok(match bytes {
            None => LoadedRecord::Missing,
            Some(bytes) if bytes.is_empty() => LoadedRecord::Missing,
            Some(bytes) if bytes.len() > max_bytes => LoadedRecord::Oversized,
            Some(bytes) => LoadedRecord::Encoded(bytes),
        })
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        self.pool.del::<(), _>(key(id)).await.map_err(backend_error)
    }
}
