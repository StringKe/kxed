/// Cron 计划在当前进程视角下的归属判定结果，由宿主注入的 [`CronPlacement`] 提供。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CronOwnership {
    /// 当前进程负责触发该计划。
    Owned,
    /// 其他进程持有归属，当前进程仅推进游标而不触发。
    Foreign,
    /// 候选集为空或归属视图暂未就绪，暂停触发与游标推进。
    Unavailable,
}

/// `send_seen_handoff` 交接投递失败：交接未送达时直接转为本地游标接管，无需区分具体网络原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CronHandoffError {
    Unreachable,
}

/// `send_seen_handoff` 返回的异步应答：携带对端原样回传的字节，由调用方解码。
pub type CronHandoffFuture = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<bytes::Bytes, CronHandoffError>> + Send>,
>;

/// `announce_schedule` 返回的扇出应答集合：收录已送达成员的应答字节，不可达成员忽略。
pub type CronAnnounceFuture =
    std::pin::Pin<Box<dyn std::future::Future<Output = Vec<bytes::Bytes>> + Send>>;

/// 单轮跨节点扇出的应答与不可达计数：取消确认与停摆恢复探测均要求 `unreachable == 0` 且全部应答给出确定结论。
pub struct CronRound {
    pub replies: Vec<bytes::Bytes>,
    pub unreachable: usize,
}

pub type CronRoundFuture = std::pin::Pin<Box<dyn std::future::Future<Output = CronRound> + Send>>;

impl CronRound {
    /// 无远端对端时的确定空轮次（单进程或集群仅剩本机具备调度资格）。
    pub fn empty() -> Self {
        Self {
            replies: Vec::new(),
            unreachable: 0,
        }
    }
}

/// 显式内存模式下的 Cron 归属判定与跨节点交接、宣告、取消 SPI；所有判定方法须无阻塞、无 panic。
pub trait CronPlacement: Send + Sync + 'static {
    fn ownership(&self, schedule: &[u8; 16]) -> CronOwnership;

    /// 将已触发窗口交接载荷转发至 `schedule` 当前的持有节点，不解析字节内容。
    fn send_seen_handoff(
        &self,
        schedule: &[u8; 16],
        payload: bytes::Bytes,
        deadline: std::time::Duration,
    ) -> CronHandoffFuture;

    /// 进程退出调度候选集时的交接转发：剔除本机后重选接任节点并投递已触发窗口。
    fn send_seen_handoff_on_exit(
        &self,
        schedule: &[u8; 16],
        payload: bytes::Bytes,
        deadline: std::time::Duration,
    ) -> CronHandoffFuture {
        self.send_seen_handoff(schedule, payload, deadline)
    }

    /// 向除本机外的全部调度成员广播计划模板；单进程默认返回空集合。
    fn announce_schedule(
        &self,
        payload: bytes::Bytes,
        deadline: std::time::Duration,
    ) -> CronAnnounceFuture {
        let _ = (payload, deadline);
        Box::pin(async { Vec::new() })
    }

    /// 定向重宣告：本机持有模板但归属为 `Foreign` 时，剔除本机后向目标持有节点投递模板。
    fn announce_schedule_to_owner(
        &self,
        schedule: &[u8; 16],
        payload: bytes::Bytes,
        deadline: std::time::Duration,
    ) -> CronAnnounceFuture {
        let _ = (schedule, payload, deadline);
        Box::pin(async { Vec::new() })
    }

    /// 向除本机外的全部调度成员扇出取消请求；单进程默认返回空轮次并直接视为已完成。
    fn cancel_schedule(
        &self,
        payload: bytes::Bytes,
        deadline: std::time::Duration,
    ) -> CronRoundFuture {
        let _ = (payload, deadline);
        Box::pin(async { CronRound::empty() })
    }

    /// 停摆恢复围栏的只读探测扇出，携带 `unreachable` 计数以区分无远端对端与对端失联。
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

/// 单进程默认 Cron 归属实现：本机恒为持有节点，跨节点交接恒返回 `Unreachable`。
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
