//! Redis Streams 传输接口与共享 [`RedisPool`] 实现。

mod batch_script;
mod codec;

pub use codec::{
    is_busygroup_error, parse_xautoclaim_value, parse_xreadgroup_value, stream_key_for_pipeline,
    RedisAutoClaimReply, RedisStreamEntry, RedisStreamEnvelope,
};

use crate::redis::fred::prelude::StreamsInterface;
use crate::redis::fred::types::streams::{XCapKind, XCapTrim, XID};
use crate::redis::fred::types::Value as RedisValue;
use crate::redis::RedisPool;
use async_trait::async_trait;
use std::time::Duration;

/// 原子批量写入 Redis Stream 的返回结果：容量充足时返回写入的全部条目 ID，超限时拒绝整批并返回当前长度。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RedisBatchAddOutcome {
    Added(Vec<String>),
    Full { current_len: usize },
}

/// Redis Stream 客户端传输抽象，生产环境由 [`FredStreamTransport`] 经共享 [`RedisPool`] 实现。
#[async_trait]
pub trait RedisStreamTransport: Send + Sync + 'static {
    async fn xadd_capped(
        &self,
        stream_key: &str,
        max_len: usize,
        fields: Vec<(String, String)>,
    ) -> Result<String, String>;

    /// 在单次原子操作内校验 `XLEN + entries.len() <= max_len` 并批量追加记录，超限时拒绝整批且不裁掉未消费记录。
    async fn xadd_batch_if_capacity(
        &self,
        stream_key: &str,
        max_len: usize,
        entries: &[Vec<(String, String)>],
    ) -> Result<RedisBatchAddOutcome, String> {
        if entries.is_empty() {
            return Ok(RedisBatchAddOutcome::Added(Vec::new()));
        }
        let current_len = self.xlen(stream_key).await?;
        if current_len.saturating_add(entries.len()) > max_len {
            return Ok(RedisBatchAddOutcome::Full { current_len });
        }
        let mut ids = Vec::with_capacity(entries.len());
        for fields in entries {
            ids.push(
                self.xadd_capped(stream_key, max_len, fields.clone())
                    .await?,
            );
        }
        Ok(RedisBatchAddOutcome::Added(ids))
    }

    async fn xgroup_create_mkstream(&self, stream_key: &str, group: &str) -> Result<(), String>;

    async fn xreadgroup(
        &self,
        stream_key: &str,
        group: &str,
        consumer: &str,
        count: usize,
        block: Option<Duration>,
    ) -> Result<Vec<RedisStreamEntry>, String>;

    async fn xautoclaim(
        &self,
        stream_key: &str,
        group: &str,
        consumer: &str,
        min_idle: Duration,
        start_cursor: &str,
        count: usize,
    ) -> Result<RedisAutoClaimReply, String>;

    async fn xack(&self, stream_key: &str, group: &str, ids: &[String]) -> Result<u64, String>;

    async fn xlen(&self, stream_key: &str) -> Result<usize, String>;
}

/// 复用 `RedisPlugin` 共享连接池 [`RedisPool`] 的真实 Redis Streams 传输实现。
#[derive(Clone)]
pub struct FredStreamTransport {
    pool: RedisPool,
}

impl FredStreamTransport {
    pub fn new(pool: RedisPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl RedisStreamTransport for FredStreamTransport {
    async fn xadd_capped(
        &self,
        stream_key: &str,
        max_len: usize,
        fields: Vec<(String, String)>,
    ) -> Result<String, String> {
        let cap = (XCapKind::MaxLen, XCapTrim::AlmostExact, max_len as i64);
        self.pool
            .xadd(stream_key, false, cap, XID::Auto, fields)
            .await
            .map_err(|error| error.to_string())
    }

    async fn xadd_batch_if_capacity(
        &self,
        stream_key: &str,
        max_len: usize,
        entries: &[Vec<(String, String)>],
    ) -> Result<RedisBatchAddOutcome, String> {
        batch_script::eval_batch_xadd(&self.pool, stream_key, max_len, entries).await
    }

    async fn xgroup_create_mkstream(&self, stream_key: &str, group: &str) -> Result<(), String> {
        match self
            .pool
            .xgroup_create::<(), _, _, _>(stream_key, group, "0", true)
            .await
        {
            Ok(()) => Ok(()),
            Err(error) if is_busygroup_error(&error.to_string()) => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }

    async fn xreadgroup(
        &self,
        stream_key: &str,
        group: &str,
        consumer: &str,
        count: usize,
        block: Option<Duration>,
    ) -> Result<Vec<RedisStreamEntry>, String> {
        let block_ms = block.map(|duration| duration.as_millis().max(1) as u64);
        let value: RedisValue = self
            .pool
            .xreadgroup(
                group,
                consumer,
                Some(count as u64),
                block_ms,
                false,
                stream_key,
                XID::NewInGroup,
            )
            .await
            .map_err(|error| error.to_string())?;
        parse_xreadgroup_value(value)
    }

    async fn xautoclaim(
        &self,
        stream_key: &str,
        group: &str,
        consumer: &str,
        min_idle: Duration,
        start_cursor: &str,
        count: usize,
    ) -> Result<RedisAutoClaimReply, String> {
        let value: RedisValue = self
            .pool
            .xautoclaim(
                stream_key,
                group,
                consumer,
                min_idle.as_millis() as u64,
                start_cursor,
                Some(count as u64),
                false,
            )
            .await
            .map_err(|error| error.to_string())?;
        parse_xautoclaim_value(value)
    }

    async fn xack(&self, stream_key: &str, group: &str, ids: &[String]) -> Result<u64, String> {
        if ids.is_empty() {
            return Ok(0);
        }
        // 单次 pipeline 顺序执行 XACK + XDEL，回收已确认消息以使 XLEN 准确反映未消费积压。
        let pipeline = self.pool.next_connected().pipeline();
        pipeline
            .xack::<(), _, _, _>(stream_key, group, ids.to_vec())
            .await
            .map_err(|error| error.to_string())?;
        pipeline
            .xdel::<(), _, _>(stream_key, ids.to_vec())
            .await
            .map_err(|error| error.to_string())?;
        let mut results = pipeline.try_all::<RedisValue>().await.into_iter();
        let acked = match results.next() {
            Some(Ok(value)) => value.convert::<u64>().map_err(|error| error.to_string())?,
            Some(Err(error)) => return Err(error.to_string()),
            None => 0,
        };
        if let Some(Err(error)) = results.next() {
            tracing::debug!(
                stream_key = %stream_key,
                count = ids.len(),
                error = %error,
                "redis XDEL after XACK failed"
            );
        }
        Ok(acked)
    }

    async fn xlen(&self, stream_key: &str) -> Result<usize, String> {
        let len: u64 = self
            .pool
            .xlen(stream_key)
            .await
            .map_err(|error| error.to_string())?;
        Ok(usize::try_from(len).unwrap_or(usize::MAX))
    }
}
