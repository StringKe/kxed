use crate::task::cron::CronScheduleId;
use crate::task::runtime::CronRecord;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 取消协议的载荷远小于这个上限，只是给 postcard 一个安全边界。
pub(crate) const CANCEL_PAYLOAD_LIMIT: usize = 256;

/// 跨进程取消请求载荷；同内容重建复用同一个 `CronScheduleId`，通过 `incarnation` 区分目标代次与迟到的低代次取消。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CronCancelRequest {
    pub schedule_id: CronScheduleId,
    pub incarnation: u64,
}

/// 接收端对单次取消请求的确定应答，三种结论均代表目标代次在对端已停止触发。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CronCancelReply {
    Cancelled,
    NotFound,
    StaleIncarnation,
}

/// 发起方在扇出前持锁完成的本地判定：原子执行读代次、停本地记录与写墓碑，防止并发换代吞没取消状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CronCancelStart {
    /// 同 ID 已存在更高代次，当前句柄代次已失效。
    Superseded,
    /// 同代或更高代次的取消已完成确认。
    Settled,
    /// 墓碑已记为待确认，准备按 `incarnation` 向对端扇出。
    Pending {
        incarnation: u64,
        /// 本次操作是否实际终止了一条活跃记录。
        killed_live: bool,
    },
}

/// `CronRuntime::insert` 插入计划记录的结果。
pub(crate) enum CronInsert {
    /// 本地新建记录（含替换更低代次记录的情形）。
    Fresh(Arc<CronRecord>),
    /// 本地已存在同 ID 且代次不低于入站帧的活跃记录。
    Present(Arc<CronRecord>),
    /// 本地已在不低于该代次的水位上取消了该计划。
    Cancelled(u64),
}

impl CronCancelRequest {
    pub fn encode(&self) -> Option<bytes::Bytes> {
        crate::task::codec::encode_bounded(self, CANCEL_PAYLOAD_LIMIT).ok()
    }
}
