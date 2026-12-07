use super::snowflake::{
    SnowflakeId, DEFAULT_EPOCH_MS, MAX_NODE_ID, MAX_SEQUENCE, MAX_TIMESTAMP_OFFSET_MS,
    SEQUENCE_BITS,
};
use super::IdError;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// 默认允许自动平滑吸收的最大时钟回拨阈值（毫秒）。
pub const DEFAULT_MAX_BACKWARD_DRIFT_MS: u64 = 5;

const STATE_EMPTY: u64 = u64::MAX;
const WALL_EMPTY: u64 = u64::MAX;

type ClockFn = Arc<dyn Fn() -> u64 + Send + Sync>;

/// [`SnowflakeGenerator`] 配置项。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SnowflakeConfig {
    /// 节点编号（`0..=1023`）。
    pub node_id: u16,
    /// 自定义纪元（Unix 毫秒，默认 `2025-01-01T00:00:00Z`）。
    pub epoch_ms: u64,
    /// 小幅时钟回拨平滑容忍上限（毫秒，默认 `5ms`）；超过该阈值时 `try_next_id` 返回 `ClockMovedBackwards`。
    pub max_backward_drift_ms: u64,
}

impl SnowflakeConfig {
    /// 使用默认纪元与默认回拨阈值（5ms）构造配置。
    pub fn new(node_id: u16) -> Result<Self, IdError> {
        let config = Self {
            node_id,
            epoch_ms: DEFAULT_EPOCH_MS,
            max_backward_drift_ms: DEFAULT_MAX_BACKWARD_DRIFT_MS,
        };
        config.validate()?;
        Ok(config)
    }

    /// 设置自定义纪元（Unix 毫秒）。
    pub fn with_epoch_ms(mut self, epoch_ms: u64) -> Self {
        self.epoch_ms = epoch_ms;
        self
    }

    /// 设置允许自动平滑吸收的时钟回拨阈值（毫秒）。
    pub fn with_max_backward_drift_ms(mut self, drift_ms: u64) -> Self {
        self.max_backward_drift_ms = drift_ms;
        self
    }

    /// 校验配置合法性。
    pub fn validate(&self) -> Result<(), IdError> {
        if self.node_id > MAX_NODE_ID {
            return Err(IdError::InvalidNodeId {
                node_id: self.node_id,
                max: MAX_NODE_ID,
            });
        }
        Ok(())
    }
}

/// 无锁原子 CAS（`AtomicU64`）64 位 Snowflake ID 生成器，零 `Mutex` 争用。
/// 单原子打包 `(timestamp_offset_ms: 41 bits, sequence: 12 bits)` 并独立追踪最大系统时钟以精确区分突发借位与真实回拨。
pub struct SnowflakeGenerator {
    node_id: u16,
    epoch_ms: u64,
    max_backward_drift_ms: u64,
    state: AtomicU64,
    max_observed_wall_offset: AtomicU64,
    clock: Option<ClockFn>,
}

impl fmt::Debug for SnowflakeGenerator {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SnowflakeGenerator")
            .field("node_id", &self.node_id)
            .field("epoch_ms", &self.epoch_ms)
            .field("max_backward_drift_ms", &self.max_backward_drift_ms)
            .finish()
    }
}

impl SnowflakeGenerator {
    /// 按配置创建使用系统实时时钟的生成器。
    pub fn new(config: SnowflakeConfig) -> Result<Self, IdError> {
        config.validate()?;
        Ok(Self {
            node_id: config.node_id,
            epoch_ms: config.epoch_ms,
            max_backward_drift_ms: config.max_backward_drift_ms,
            state: AtomicU64::new(STATE_EMPTY),
            max_observed_wall_offset: AtomicU64::new(WALL_EMPTY),
            clock: None,
        })
    }

    /// 按配置与自定义毫秒时钟源创建生成器（适合时钟回拨与边界确定性测试）。
    pub fn with_clock<F>(config: SnowflakeConfig, clock: F) -> Result<Self, IdError>
    where
        F: Fn() -> u64 + Send + Sync + 'static,
    {
        config.validate()?;
        Ok(Self {
            node_id: config.node_id,
            epoch_ms: config.epoch_ms,
            max_backward_drift_ms: config.max_backward_drift_ms,
            state: AtomicU64::new(STATE_EMPTY),
            max_observed_wall_offset: AtomicU64::new(WALL_EMPTY),
            clock: Some(Arc::new(clock)),
        })
    }

    /// 当前生成器使用的节点编号（`0..=1023`）。
    pub const fn node_id(&self) -> u16 {
        self.node_id
    }

    /// 当前生成器使用的纪元（Unix 毫秒）。
    pub const fn epoch_ms(&self) -> u64 {
        self.epoch_ms
    }

    /// 生成下一个严格递增的 [`SnowflakeId`]；当系统时钟发生超过阈值的回拨或超出 41 位时间范围时返回错误。
    pub fn try_next_id(&self) -> Result<SnowflakeId, IdError> {
        let now_unix_ms = self.now_unix_ms();
        let now_offset = self.checked_offset(now_unix_ms)?;
        let (now_unix_ms, now_offset) = self.check_wall_clock(now_unix_ms, now_offset)?;
        self.advance_state(now_offset, now_unix_ms)
    }

    /// 生成下一个严格递增的 [`SnowflakeId`]，绝不重复：
    /// 若遇大幅时钟回拨，自动沿单调逻辑时钟继续推进兜底；
    /// 仅当 41 位时间戳与 12 位序列号空间 `(MAX_TIMESTAMP_OFFSET_MS, MAX_SEQUENCE)` 彻底耗尽时 panic，严禁回绕产生重复 ID。
    pub fn next_id(&self) -> SnowflakeId {
        match self.try_next_id() {
            Ok(id) => id,
            Err(_) => self.advance_logical_fallback(),
        }
    }

    /// 生成下一个原始 `i64` 数值 ID。
    pub fn next_id_i64(&self) -> i64 {
        self.next_id().as_i64()
    }

    fn now_unix_ms(&self) -> u64 {
        if let Some(clock) = &self.clock {
            return clock();
        }
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0)
    }

    fn checked_offset(&self, now_unix_ms: u64) -> Result<u64, IdError> {
        let Some(offset) = now_unix_ms.checked_sub(self.epoch_ms) else {
            return Err(IdError::TimestampOutOfRange {
                timestamp_ms: now_unix_ms,
                epoch_ms: self.epoch_ms,
                max_offset_ms: MAX_TIMESTAMP_OFFSET_MS,
            });
        };
        if offset > MAX_TIMESTAMP_OFFSET_MS {
            return Err(IdError::TimestampOutOfRange {
                timestamp_ms: now_unix_ms,
                epoch_ms: self.epoch_ms,
                max_offset_ms: MAX_TIMESTAMP_OFFSET_MS,
            });
        }
        Ok(offset)
    }

    fn check_wall_clock(
        &self,
        mut now_unix_ms: u64,
        mut now_offset: u64,
    ) -> Result<(u64, u64), IdError> {
        const MAX_STALE_RESAMPLES: u8 = 4;
        let mut resamples = 0_u8;
        let mut observed = self.max_observed_wall_offset.load(Ordering::Acquire);
        loop {
            if observed == WALL_EMPTY {
                match self.max_observed_wall_offset.compare_exchange_weak(
                    WALL_EMPTY,
                    now_offset,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => return Ok((now_unix_ms, now_offset)),
                    Err(actual) => {
                        observed = actual;
                        continue;
                    }
                }
            }
            if now_offset >= observed {
                if now_offset == observed {
                    return Ok((now_unix_ms, now_offset));
                }
                match self.max_observed_wall_offset.compare_exchange_weak(
                    observed,
                    now_offset,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => return Ok((now_unix_ms, now_offset)),
                    Err(actual) => {
                        observed = actual;
                        continue;
                    }
                }
            }
            let drift_ms = observed - now_offset;
            if drift_ms > self.max_backward_drift_ms {
                // 高并发下当前线程可能在采样 now_unix_ms 后被 OS 抢占，导致样本落后于其他线程推进的墙钟。
                // 仅当重采样的真实墙钟未前进或仍落后超过阈值时才判定为系统时钟回拨。
                if resamples < MAX_STALE_RESAMPLES {
                    let fresh_unix_ms = self.now_unix_ms();
                    let fresh_offset = self.checked_offset(fresh_unix_ms)?;
                    if fresh_offset > now_offset {
                        now_unix_ms = fresh_unix_ms;
                        now_offset = fresh_offset;
                        resamples += 1;
                        observed = self.max_observed_wall_offset.load(Ordering::Acquire);
                        continue;
                    }
                }
                return Err(IdError::ClockMovedBackwards {
                    last_ms: self.epoch_ms.saturating_add(observed),
                    now_ms: now_unix_ms,
                    drift_ms,
                });
            }
            return Ok((now_unix_ms, now_offset));
        }
    }

    fn advance_state(&self, now_offset: u64, now_unix_ms: u64) -> Result<SnowflakeId, IdError> {
        let mut state = self.state.load(Ordering::Acquire);
        loop {
            let (next_ts, next_seq) = if state == STATE_EMPTY {
                (now_offset, 0_u16)
            } else {
                let (last_ts, last_seq) = unpack_state(state);
                if now_offset > last_ts {
                    (now_offset, 0_u16)
                } else if last_seq < MAX_SEQUENCE {
                    (last_ts, last_seq + 1)
                } else {
                    let bumped = last_ts.saturating_add(1);
                    if bumped > MAX_TIMESTAMP_OFFSET_MS {
                        return Err(IdError::TimestampOutOfRange {
                            timestamp_ms: now_unix_ms,
                            epoch_ms: self.epoch_ms,
                            max_offset_ms: MAX_TIMESTAMP_OFFSET_MS,
                        });
                    }
                    (bumped, 0_u16)
                }
            };
            let packed = pack_state(next_ts, next_seq);
            match self.state.compare_exchange_weak(
                state,
                packed,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Ok(SnowflakeId::from_parts_unchecked(
                        next_ts,
                        self.node_id,
                        next_seq,
                    ));
                }
                Err(actual) => {
                    state = actual;
                    std::hint::spin_loop();
                }
            }
        }
    }

    fn advance_logical_fallback(&self) -> SnowflakeId {
        self.try_advance_logical_fallback().unwrap_or_else(|err| {
            panic!(
                "snowflake logical clock exhausted at (MAX_TIMESTAMP_OFFSET_MS, MAX_SEQUENCE); refusing to wrap and emit duplicate ID: {err}"
            )
        })
    }

    fn try_advance_logical_fallback(&self) -> Result<SnowflakeId, IdError> {
        let mut state = self.state.load(Ordering::Acquire);
        loop {
            let (next_ts, next_seq) = if state == STATE_EMPTY {
                (0_u64, 0_u16)
            } else {
                let (last_ts, last_seq) = unpack_state(state);
                if last_seq < MAX_SEQUENCE {
                    (last_ts, last_seq + 1)
                } else if last_ts < MAX_TIMESTAMP_OFFSET_MS {
                    (last_ts + 1, 0_u16)
                } else {
                    return Err(IdError::TimestampOutOfRange {
                        timestamp_ms: self.epoch_ms.saturating_add(MAX_TIMESTAMP_OFFSET_MS),
                        epoch_ms: self.epoch_ms,
                        max_offset_ms: MAX_TIMESTAMP_OFFSET_MS,
                    });
                }
            };
            let packed = pack_state(next_ts, next_seq);
            match self.state.compare_exchange_weak(
                state,
                packed,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Ok(SnowflakeId::from_parts_unchecked(
                        next_ts,
                        self.node_id,
                        next_seq,
                    ));
                }
                Err(actual) => {
                    state = actual;
                    std::hint::spin_loop();
                }
            }
        }
    }
}

const fn pack_state(ts_offset: u64, seq: u16) -> u64 {
    (ts_offset << SEQUENCE_BITS) | (seq as u64)
}

const fn unpack_state(state: u64) -> (u64, u16) {
    let ts_offset = state >> SEQUENCE_BITS;
    let seq = (state & (MAX_SEQUENCE as u64)) as u16;
    (ts_offset, seq)
}
