use bytes::Bytes;
use kxed_runtime::task::{
    CronAnnounceFuture, CronHandoffError, CronHandoffFuture, CronOwnership, CronPlacement,
    TaskService,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// 受控 `CronPlacement`：`ownership` 由 `foreign` 原子开关翻转；`send_seen_handoff` 本地转发给 `peer`，无 `peer` 时恒返回不可达。
pub struct TogglePlacement {
    foreign: AtomicBool,
    pub peer: Arc<OnceLock<TaskService>>,
}

impl TogglePlacement {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            foreign: AtomicBool::new(false),
            peer: Arc::new(OnceLock::new()),
        })
    }

    pub fn flip_to_foreign(&self) {
        self.foreign.store(true, Ordering::Release);
    }
}

impl CronPlacement for TogglePlacement {
    fn ownership(&self, _schedule: &[u8; 16]) -> CronOwnership {
        if self.foreign.load(Ordering::Acquire) {
            CronOwnership::Foreign
        } else {
            CronOwnership::Owned
        }
    }

    fn send_seen_handoff(
        &self,
        _schedule: &[u8; 16],
        payload: Bytes,
        _deadline: Duration,
    ) -> CronHandoffFuture {
        let peer = self.peer.clone();
        Box::pin(async move {
            let Some(service) = peer.get() else {
                return Err(CronHandoffError::Unreachable);
            };
            service
                .accept_seen_handoff(payload)
                .await
                .map_err(|_| CronHandoffError::Unreachable)
        })
    }
}

/// 第一次宣告永不返回，后续宣告无对端应答，用于让发起方在发布扇出中途被调用方丢弃后重试同内容注册。
pub struct StallFirstAnnounce {
    announced: AtomicUsize,
}

impl StallFirstAnnounce {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            announced: AtomicUsize::new(0),
        })
    }

    pub fn announced(&self) -> usize {
        self.announced.load(Ordering::Acquire)
    }
}

impl CronPlacement for StallFirstAnnounce {
    fn ownership(&self, _schedule: &[u8; 16]) -> CronOwnership {
        CronOwnership::Foreign
    }

    fn send_seen_handoff(
        &self,
        _schedule: &[u8; 16],
        _payload: Bytes,
        _deadline: Duration,
    ) -> CronHandoffFuture {
        Box::pin(async { Err(CronHandoffError::Unreachable) })
    }

    fn announce_schedule(&self, _payload: Bytes, _deadline: Duration) -> CronAnnounceFuture {
        let first = self.announced.fetch_add(1, Ordering::AcqRel) == 0;
        Box::pin(async move {
            if first {
                std::future::pending::<()>().await;
            }
            Vec::new()
        })
    }
}

/// 每轮宣告切换对端，构造每轮都遇到更高代次取消记录的序列，验证发布循环在有限轮数内终止。
pub struct RoundRobinPlacement {
    peers: Vec<Arc<TaskService>>,
    round: AtomicUsize,
}

impl RoundRobinPlacement {
    pub fn new(peers: Vec<Arc<TaskService>>) -> Arc<Self> {
        Arc::new(Self {
            peers,
            round: AtomicUsize::new(0),
        })
    }

    pub fn rounds(&self) -> usize {
        self.round.load(Ordering::Acquire)
    }
}

impl CronPlacement for RoundRobinPlacement {
    fn ownership(&self, _schedule: &[u8; 16]) -> CronOwnership {
        CronOwnership::Owned
    }

    fn send_seen_handoff(
        &self,
        _schedule: &[u8; 16],
        _payload: Bytes,
        _deadline: Duration,
    ) -> CronHandoffFuture {
        Box::pin(async { Err(CronHandoffError::Unreachable) })
    }

    fn announce_schedule(&self, payload: Bytes, _deadline: Duration) -> CronAnnounceFuture {
        let round = self.round.fetch_add(1, Ordering::AcqRel);
        let peer = self.peers.get(round).cloned();
        Box::pin(async move {
            match peer {
                Some(peer) => peer
                    .accept_cron_admit(payload)
                    .await
                    .ok()
                    .into_iter()
                    .collect(),
                None => Vec::new(),
            }
        })
    }
}
