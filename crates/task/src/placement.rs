/// 某个 cron schedule 在当前进程眼中的归属判定结果。`kxed-task` 不认识
/// `NodeId`、membership 或 HRW，只消费这三种结果，判定逻辑完全外包给
/// facade 注入的 [`CronPlacement`]。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CronOwnership {
    /// 本进程就是这条 schedule 当前应该触发的进程。
    Owned,
    /// 另一个进程是 owner，本进程只推进 cursor，不触发。
    Foreign,
    /// 候选集为空或判定暂时不可得（例如 fabric 尚未 primed）：既不触发也不推进。
    Unavailable,
}

/// `send_seen_handoff` 的失败结果。`kxed-task` 只需要知道「这次交接没有送达」，
/// 不需要区分对端不可达、超时或路由失败——handoff 是优化，任何失败都直接
/// 落地为本地 cursor 接管，不阻塞任何调度路径。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CronHandoffError {
    Unreachable,
}

/// `send_seen_handoff` 的返回类型：`Ok` 携带对端原样回传的应答字节，
/// 解码交给调用方（`kxed-task` 自己），实现者只负责路由。
pub type CronHandoffFuture = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<bytes::Bytes, CronHandoffError>> + Send>,
>;

/// cron 归属判定的 SPI。`schedule` 是内容派生的 16 字节 schedule identity，
/// 对实现者不透明，只是一个可以喂给 rendezvous hashing 之类算法的稳定 key。
/// 实现者必须无阻塞、无恐慌：`take_due_owned` 在调度器主循环里同步调用它。
pub trait CronPlacement: Send + Sync + 'static {
    fn ownership(&self, schedule: &[u8; 16]) -> CronOwnership;

    /// 把 seen window handoff 的 wire 载荷送到 `schedule` 当前的 owner。
    /// `payload` 与应答字节都是 `kxed-task` 自己编解码的不透明字节，
    /// 实现者只负责按 `schedule` 找到目标并转发，不解析内容；`NodeId` 不出现在这个签名里。
    fn send_seen_handoff(
        &self,
        schedule: &[u8; 16],
        payload: bytes::Bytes,
        deadline: std::time::Duration,
    ) -> CronHandoffFuture;
}

/// `N=1` 默认实现：本进程恒为每条 schedule 的 owner，行为与「不接入 Fabric
/// 归属判定」的历史版本完全一致。没有对端可交接，`send_seen_handoff` 恒失败。
pub struct LocalCronPlacement;

impl CronPlacement for LocalCronPlacement {
    fn ownership(&self, _schedule: &[u8; 16]) -> CronOwnership {
        CronOwnership::Owned
    }

    fn send_seen_handoff(
        &self,
        _schedule: &[u8; 16],
        _payload: bytes::Bytes,
        _deadline: std::time::Duration,
    ) -> CronHandoffFuture {
        Box::pin(async { Err(CronHandoffError::Unreachable) })
    }
}
