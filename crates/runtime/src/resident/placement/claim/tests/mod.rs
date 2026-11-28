mod excluded;
mod fanout;
mod fencing;
mod graceful;
mod handshake;
mod non_hosting;
mod overflow;
mod release_deadline;
mod skip;

use super::*;
use crate::fabric::placement::key_digest;
use crate::fabric::{AskHandlerError, Envelope, MailboxHandler};
use crate::resident::settings::ResidentSettings;
use crate::resident::table::ResidentKey;
use crate::resident::wire::{self, ResidentReleaseOutcome, ResidentReleaseReply};
use crate::resident::ResidentId;
use bytes::Bytes;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicUsize;

fn node(id: u128) -> NodeId {
    NodeId(id)
}

fn digest(id: &str) -> [u8; 16] {
    key_digest("kxed.resident.tests.claim", id)
}

fn settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_duration: Duration::from_secs(3),
        placement_claim_grace: Duration::from_secs(1),
        ..ResidentSettings::default()
    }
}

/// 接管窗口设为 5s 以覆盖免握手下界（默认 4.5s），供断言免探测跳过成立的用例使用。
fn skip_settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_duration: Duration::from_secs(4),
        placement_claim_grace: Duration::from_secs(1),
        ..ResidentSettings::default()
    }
}

#[test]
fn predecessors_are_every_current_peer_plus_recent_departures_minus_local() {
    let local = node(1);
    let t0 = Instant::now();
    let previous = PlacementView::bootstrap(local, t0);
    // `node(2)` 在窗口外离开，`node(3)` 在窗口内离开，`node(4)` 与 `node(5)` 仍在视图中。
    let with_two =
        PlacementView::build(local, &previous, &[(local, 1), (node(2), 1)], false, t0, t0);
    let long_ago = t0 + Duration::from_secs(1);
    let with_three = PlacementView::build(
        local,
        &with_two,
        &[(local, 1), (node(3), 1)],
        false,
        long_ago,
        long_ago,
    );
    let recent = t0 + Duration::from_secs(10);
    let current = PlacementView::build(
        local,
        &with_three,
        &[(local, 1), (node(4), 1), (node(5), 1)],
        false,
        recent,
        recent,
    );

    let found = predecessors(&current, local, recent - Duration::from_secs(4));
    assert!(!found.contains(&local));
    assert!(!found.contains(&node(2)), "窗口外离开的节点不属于前任");
    for expected in [node(3), node(4), node(5)] {
        assert_eq!(found.iter().filter(|&&n| n == expected).count(), 1);
    }
}

#[test]
fn hrw_rank_does_not_prune_predecessors() {
    // 任意候选节点都可能是本机加入前视图的赢家，不能按当前 HRW 排名裁剪前任集合。
    let local = node(1);
    let t0 = Instant::now();
    let previous = PlacementView::bootstrap(local, t0);
    let nodes: Vec<(NodeId, u64)> = (1..=8).map(|id| (node(id), 1)).collect();
    let current = PlacementView::build(local, &previous, &nodes, false, t0, t0);
    let found = predecessors(&current, local, t0);
    assert_eq!(found.len(), 7);
}

type AskFuture = Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>>;

/// 按预设脚本依次应答释放询问的模拟前任，通过本地 `FabricHandle` 分发而不依赖真实网络。
struct ScriptedRelease {
    calls: Arc<AtomicUsize>,
    script: Vec<ResidentReleaseOutcome>,
    /// 前任回报的 fence 高水位，接管方必须将本地下一枚 fence 推高至其上方。
    fence: u64,
}

impl MailboxHandler for ScriptedRelease {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        let index = self
            .calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let outcome = *self
            .script
            .get(index)
            .unwrap_or_else(|| self.script.last().expect("non-empty script"));
        let reply = ResidentReleaseReply::new(outcome, self.fence);
        Box::pin(
            async move { Ok(wire::encode_bounded(&reply, wire::MAX_PAYLOAD).expect("reply fits")) },
        )
    }
}

fn room_key() -> ResidentKey {
    ResidentKey {
        kind: 40_900,
        id: ResidentId::new("room-1").expect("valid id"),
    }
}

fn room_round(round: u64) -> ClaimRound {
    ClaimRound {
        key: room_key(),
        digest: digest("room-1"),
        round,
    }
}

fn fast_settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_duration: Duration::from_millis(200),
        placement_claim_grace: Duration::from_millis(50),
        ..ResidentSettings::default()
    }
}
