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

/// `announce_schedule` 的返回类型：每个送达成员原样回传的应答字节。
/// 与 `send_seen_handoff` 同一约定，解码由 `kxed-task` 负责；送不到的成员
/// 不出现在结果里，实现者不判断「接纳」与「拒绝」的区别。
pub type CronAnnounceFuture =
    std::pin::Pin<Box<dyn std::future::Future<Output = Vec<bytes::Bytes>> + Send>>;

/// 一轮扇出的结果。`replies` 是每个送达成员原样回传的应答字节，`unreachable`
/// 是这一轮里连接不上的成员数。取消与 resume fence 都要求「全员回话且每个回话
/// 都解码成确定结论」才敢下判断，只有 `replies` 分不清「没有对端」与「都失联」。
pub struct CronRound {
    pub replies: Vec<bytes::Bytes>,
    pub unreachable: usize,
}

pub type CronRoundFuture = std::pin::Pin<Box<dyn std::future::Future<Output = CronRound> + Send>>;

impl CronRound {
    /// 没有对端的轮次：`N=1` 与「集群里只剩本机有资格」都落在这里，是确定结论。
    pub fn empty() -> Self {
        Self {
            replies: Vec::new(),
            unreachable: 0,
        }
    }
}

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

    /// 退出路径专用：本进程正在离开 scheduling 资格集合，此时它自己往往还是
    /// HRW winner，`send_seen_handoff` 只会判定「目标就是自己」而放弃。实现者
    /// 应当在剔除本机之后重新选 winner，把 seen window 交给接任者。
    fn send_seen_handoff_on_exit(
        &self,
        schedule: &[u8; 16],
        payload: bytes::Bytes,
        deadline: std::time::Duration,
    ) -> CronHandoffFuture {
        self.send_seen_handoff(schedule, payload, deadline)
    }

    /// 把一条 schedule 模板扇出给全部 scheduling 资格成员（不含本机）。
    /// 没有它，HRW 会把 owner 判给根本没有这条 record 的进程，schedule 静默
    /// 永不触发。单进程实现没有对端，恒返回空应答。
    fn announce_schedule(
        &self,
        payload: bytes::Bytes,
        deadline: std::time::Duration,
    ) -> CronAnnounceFuture {
        let _ = (payload, deadline);
        Box::pin(async { Vec::new() })
    }

    /// 定向重宣告：本机持有 record 但归属判定是 `Foreign` 时只把模板投给当前
    /// owner。没有它，「持有者不是 owner、owner 没有 record」无人能打破。
    /// 实现者剔除本机后按同一 key 选 winner，没有 winner 时返回空应答。
    fn announce_schedule_to_owner(
        &self,
        schedule: &[u8; 16],
        payload: bytes::Bytes,
        deadline: std::time::Duration,
    ) -> CronAnnounceFuture {
        let _ = (schedule, payload, deadline);
        Box::pin(async { Vec::new() })
    }

    /// 把一次取消扇出给全部有资格持有这条 schedule 的成员（不含本机）。没有它，
    /// 取消只停掉发起进程的 record，真正在触发的 owner 继续跑到进程重启为止。
    /// 默认空轮次让 `N=1` 与既有第三方 placement 无需改动即视为已 settle。
    fn cancel_schedule(
        &self,
        payload: bytes::Bytes,
        deadline: std::time::Duration,
    ) -> CronRoundFuture {
        let _ = (payload, deadline);
        Box::pin(async { CronRound::empty() })
    }

    /// resume fence 的只读探测扇出。与 `announce_schedule` 同一组目标，区别只在
    /// 返回类型带 `unreachable`：停摆恢复后必须能区分「没有对端，本机就是权威」
    /// 与「对端都失联，还不知道结论」，否则被隔离的进程会自行确认然后照常触发。
    fn probe_schedule(
        &self,
        payload: bytes::Bytes,
        deadline: std::time::Duration,
    ) -> CronRoundFuture {
        let replies = self.announce_schedule(payload, deadline);
        Box::pin(async move {
            CronRound {
                replies: replies.await,
                unreachable: 0,
            }
        })
    }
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
