use crate::cron::CronScheduleId;
use crate::runtime::CronRecord;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 取消协议的载荷远小于这个上限，只是给 postcard 一个安全边界。
pub(crate) const CANCEL_PAYLOAD_LIMIT: usize = 256;

/// 跨进程取消的 wire 载荷。`incarnation` 是判定「取消哪一代」的唯一依据：
/// 同内容重建复用同一个 `CronScheduleId`，没有代次就无法区分一份迟到的旧取消
/// 与一份针对当前计划的取消。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CronCancelRequest {
    pub schedule_id: CronScheduleId,
    pub incarnation: u64,
}

/// 接收侧对一次取消的确定结论，直接原样编码回 ask 的应答字节。三者都表示
/// 「这个代次在对端已经不会再触发」，因此发起方都当作 settle。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum CronCancelReply {
    Cancelled,
    NotFound,
    StaleIncarnation,
}

/// 发起方在扇出之前的本地判定。读代次、停本地 record 与写 tombstone 必须在
/// 同一个锁区间里做完：分成三步的话，中间的 `adopt_incarnation` 会让本机 record
/// 已经停掉却判成 `Superseded`，既不扇出也不留 pending，取消凭空消失。
pub(crate) enum CronCancelStart {
    /// 这条 id 上已经存在更高代次，本 handle 的代次早就作废，扇出只会误伤新代次。
    Superseded,
    /// 同代或更高代的取消已经确认过，这次调用只是幂等命中。
    Settled,
    /// tombstone 已经写成 pending，可以按 `incarnation` 扇出。
    Pending {
        incarnation: u64,
        /// 这一轮是不是真的停了一条还在跑的 record。
        killed_live: bool,
    },
}

/// `CronRuntime::insert` 的三种结局：调用方据它决定回什么 `CronAdmitReply`，
/// 或者在本机路径上决定要不要走扇出。
pub(crate) enum CronInsert {
    /// 本地新建了 record（可能顶替了一条更低代次的旧 record）。
    Fresh(Arc<CronRecord>),
    /// 本地已经有同 id、代次不低于来帧的 active record。
    Present(Arc<CronRecord>),
    /// 本地已经在这个代次（或更高）上取消了这条 id。
    Cancelled(u64),
}

impl CronCancelRequest {
    pub fn encode(&self) -> Option<bytes::Bytes> {
        crate::codec::encode_bounded(self, CANCEL_PAYLOAD_LIMIT).ok()
    }
}
