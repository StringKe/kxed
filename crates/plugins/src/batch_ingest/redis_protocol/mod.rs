//! Redis Streams 传输接口与共享 [`RedisPool`] 实现。

mod batch_script;
mod blocking;
mod codec;

pub use codec::{
    RedisAutoClaimReply, RedisStreamEntry, RedisStreamEnvelope, is_busygroup_error,
    parse_xautoclaim_value, parse_xreadgroup_value, stream_key_for_pipeline,
};

use crate::redis::RedisPool;
use crate::redis::fred::prelude::StreamsInterface;
use crate::redis::fred::types::Value as RedisValue;
use crate::redis::fred::types::streams::{XCapKind, XCapTrim, XID};
use async_trait::async_trait;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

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

    /// 支持取消信号的 `XREADGROUP`：停领时底层实现应主动解除服务端阻塞读，避免丢弃本地 Future 后服务端仍将新消息划归旧消费者。
    async fn xreadgroup_cancellable(
        &self,
        stream_key: &str,
        group: &str,
        consumer: &str,
        count: usize,
        block: Option<Duration>,
        cancel: CancellationToken,
    ) -> Result<Vec<RedisStreamEntry>, String> {
        if cancel.is_cancelled() {
            return Ok(Vec::new());
        }
        tokio::select! {
            biased;
            () = cancel.cancelled() => Ok(Vec::new()),
            res = self.xreadgroup(stream_key, group, consumer, count, block) => res,
        }
    }

    /// 将停领竞态下已划归本消费者但尚未处理的条目在 PEL 中的空闲时间推进至 `min_idle`，使其无需等待完整超时即可被其他实例接手，且绝不提前 `XACK`。
    async fn release_pending(
        &self,
        _stream_key: &str,
        _group: &str,
        _consumer: &str,
        _ids: &[String],
        _min_idle: Duration,
    ) -> Result<(), String> {
        Ok(())
    }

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
        let client = self.pool.next().clone();
        let mut guard = block.map(|_| blocking::UnblockOnDrop::new(client.clone()));
        let value: RedisValue = client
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
        if let Some(guard) = guard.as_mut() {
            guard.disarm();
        }
        parse_xreadgroup_value(value)
    }

    async fn xreadgroup_cancellable(
        &self,
        stream_key: &str,
        group: &str,
        consumer: &str,
        count: usize,
        block: Option<Duration>,
        cancel: CancellationToken,
    ) -> Result<Vec<RedisStreamEntry>, String> {
        if cancel.is_cancelled() {
            return Ok(Vec::new());
        }
        let Some(block_duration) = block else {
            return self
                .xreadgroup(stream_key, group, consumer, count, None)
                .await;
        };
        blocking::xreadgroup_blocking(
            self.pool.next().clone(),
            stream_key,
            group,
            consumer,
            count,
            block_duration,
            cancel,
        )
        .await
    }

    async fn release_pending(
        &self,
        stream_key: &str,
        group: &str,
        consumer: &str,
        ids: &[String],
        min_idle: Duration,
    ) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let idle_ms = min_idle.as_millis().max(1) as u64;
        let _: RedisValue = self
            .pool
            .xclaim(
                stream_key,
                group,
                consumer,
                0_u64,
                ids.to_vec(),
                Some(idle_ms),
                None,
                None,
                false,
                true,
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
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
        // 单键原子 Lua 脚本执行 XACK + XDEL，回收已确认消息并彻底规避 Cluster pipeline 在 MOVED/ASK 下的路由脆弱性。
        batch_script::eval_xack_and_del(&self.pool, stream_key, group, ids).await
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
