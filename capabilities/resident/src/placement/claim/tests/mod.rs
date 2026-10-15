mod excluded;
mod fanout;
mod fencing;
mod graceful;
mod handshake;
mod non_hosting;
mod release_deadline;

use super::*;
use crate::settings::ResidentSettings;
use crate::table::ResidentKey;
use crate::wire::{self, ResidentReleaseOutcome, ResidentReleaseReply};
use crate::ResidentId;
use bytes::Bytes;
use kxed_fabric::placement::key_digest;
use kxed_fabric::{AskHandlerError, Envelope, MailboxHandler};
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

/// 默认窗口（4s）盖不住不经握手的下界（默认 4.5s），所有断言「跳过成立」的用例都要
/// 一份窗口更宽的配置；握手路径的用例继续用 [`settings`]，它们不经过这条门限。
fn skip_settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_duration: Duration::from_secs(4),
        placement_claim_grace: Duration::from_secs(1),
        ..ResidentSettings::default()
    }
}

#[test]
fn a_view_that_only_contains_local_does_not_skip_the_probe_when_clustered() {
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now());
    let now = Instant::now();
    let view = PlacementView::build(local, &state.view(), &[(local, 1)], false, now, now);
    state.publish(view);
    // 刚 join、gossip 尚未收敛的进程也只看得见自己，这不是「没有前任」的证据。
    assert!(!can_skip_probe(&state, &settings(), now));
    assert_eq!(state.metrics().snapshot().claim_skipped, 0);
}

#[test]
fn single_process_deployments_skip_the_probe_immediately() {
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now()).single_process(true);
    let now = Instant::now();
    let view = PlacementView::build(local, &state.view(), &[(local, 1)], false, now, now);
    state.publish(view);
    assert!(can_skip_probe(&state, &settings(), now));
    assert_eq!(state.metrics().snapshot().claim_skipped, 1);
}

#[test]
fn does_not_skip_right_after_a_multi_candidate_view_changes() {
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now());
    let now = Instant::now();
    let view = PlacementView::build(
        local,
        &state.view(),
        &[(local, 1), (node(2), 1)],
        false,
        now,
        now,
    );
    state.publish(view);
    assert!(!can_skip_probe(&state, &settings(), now));
    assert_eq!(state.metrics().snapshot().claim_skipped, 0);
}

#[test]
fn skips_one_nanosecond_after_the_view_has_been_stable_long_enough() {
    let local = node(1);
    let now = Instant::now();
    let state = PlacementState::clustered(local, now);
    let view = PlacementView::build(
        local,
        &state.view(),
        &[(local, 1), (node(2), 1)],
        false,
        now,
        now,
    );
    state.publish(view);
    let settings = skip_settings();
    let boundary = now + claim_span(&settings);

    assert!(!can_skip_probe(
        &state,
        &settings,
        boundary - Duration::from_nanos(1)
    ));
    assert!(can_skip_probe(&state, &settings, boundary));
}

/// 「视图稳定一个 window」只能替代握手到「前任必然已被打成 degraded 并且这件事已经发布进视图」为止。
/// window 短于 [`no_handshake_floor`] 时，一个 gossip 滞后但仍存活的前任还在发放归属，
/// 它的冷激活与本机的跳过激活可以落在同一墙钟秒里；默认 4s 窗口正是这种情况。
#[test]
fn skip_probe_requires_window_to_cover_agreement_ttl() {
    let local = node(1);
    let now = Instant::now();
    let state = PlacementState::clustered(local, now);
    let view = PlacementView::build(
        local,
        &state.view(),
        &[(local, 1), (node(2), 1)],
        false,
        now,
        now,
    );
    state.publish(view);
    let defaults = ResidentSettings::default();
    assert_eq!(defaults.validate(), Ok(()));
    assert_eq!(takeover_window(&defaults), Duration::from_secs(4));
    assert!(takeover_window(&defaults) < no_handshake_floor(&defaults));

    // 视图已经稳定了远超一个 window 的时间，默认配置仍然必须走握手。
    assert!(!can_skip_probe(
        &state,
        &defaults,
        now + Duration::from_secs(60)
    ));
    assert_eq!(state.metrics().snapshot().claim_skipped, 0);

    // 同一份视图、同一个时刻，只是窗口从 4s 放宽到 5s，盖住了整条下界。
    let wide = skip_settings();
    assert_eq!(no_handshake_floor(&wide), Duration::from_millis(4500));
    assert!(takeover_window(&wide) >= no_handshake_floor(&wide));
    assert!(can_skip_probe(&state, &wide, now + Duration::from_secs(60)));
    assert_eq!(state.metrics().snapshot().claim_skipped, 1);
}

#[test]
fn predecessors_are_every_current_peer_plus_recent_departures_minus_local() {
    let local = node(1);
    let t0 = Instant::now();
    let previous = PlacementView::bootstrap(local, t0);
    // node(2) 早在窗口之前离开；node(3) 在窗口内离开；node(4)/node(5) 仍在。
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
    assert!(!found.contains(&node(2)), "窗口之前的离开不再是前任");
    for expected in [node(3), node(4), node(5)] {
        assert_eq!(found.iter().filter(|&&n| n == expected).count(), 1);
    }
}

#[test]
fn hrw_rank_does_not_prune_predecessors() {
    // 任何成员都可能是 join 之前那份视图的赢家，所以不能按当前 HRW 排名裁剪。
    let local = node(1);
    let t0 = Instant::now();
    let previous = PlacementView::bootstrap(local, t0);
    let nodes: Vec<(NodeId, u64)> = (1..=8).map(|id| (node(id), 1)).collect();
    let current = PlacementView::build(local, &previous, &nodes, false, t0, t0);
    let found = predecessors(&current, local, t0);
    assert_eq!(found.len(), 7);
}

#[test]
fn a_lease_lapse_restarts_the_takeover_window_even_if_the_view_never_changed() {
    let local = node(1);
    let t0 = Instant::now();
    let state = PlacementState::clustered(local, t0);
    let view = PlacementView::build(
        local,
        &state.view(),
        &[(local, 1), (node(2), 1)],
        false,
        t0,
        t0,
    );
    state.publish(view);
    let settings = skip_settings();
    let window = claim_span(&settings);
    state.refresh_lease(t0, settings.placement_lease_duration);
    assert!(can_skip_probe(&state, &settings, t0 + window));

    // 冻结期间进程什么都观察不到：视图没变，但租约已经失效过一次。
    let resumed = t0 + window + Duration::from_secs(30);
    assert!(state.lease_lapsed(resumed));
    state.refresh_lease(resumed, settings.placement_lease_duration);
    assert!(!can_skip_probe(&state, &settings, resumed));
    assert!(!can_skip_probe(
        &state,
        &settings,
        resumed + window - Duration::from_nanos(1)
    ));
    assert!(can_skip_probe(&state, &settings, resumed + window));
}

#[test]
fn observing_a_peer_permanently_disables_the_single_process_shortcut() {
    let local = node(1);
    let t0 = Instant::now();
    let state = PlacementState::clustered(local, t0).single_process(true);
    let view = PlacementView::build(local, &state.view(), &[(local, 1)], false, t0, t0);
    state.publish(view);
    assert!(can_skip_probe(&state, &skip_settings(), t0));

    // seeds 为空的进程也可能被对端当作 seed 主动 gossip 进来；此后「按定义
    // 没有前任」不再成立，零 RTT 短路必须永久关闭。
    state.observe_cluster_peers();
    assert!(!can_skip_probe(&state, &skip_settings(), t0));
    let window = claim_span(&skip_settings());
    assert!(can_skip_probe(&state, &skip_settings(), t0 + window));
}

/// 进程构造之后迟迟没有得到非 degraded 视图时，此前离开的前任本机从未见过，静默期从首次续约起算。
#[test]
fn the_quiet_span_starts_when_the_lease_is_first_held() {
    let local = node(1);
    let t0 = Instant::now();
    let state = PlacementState::clustered(local, t0);
    let view = PlacementView::build(local, &state.view(), &[(local, 1)], false, t0, t0);
    state.publish(view);
    let settings = skip_settings();
    let primed = t0 + Duration::from_secs(10);
    state.refresh_lease(primed, settings.placement_lease_duration);
    assert_eq!(state.ready_at(), primed);
    let span = claim_span(&settings);
    assert!(!can_skip_probe(
        &state,
        &settings,
        primed + span - Duration::from_nanos(1)
    ));
    assert!(can_skip_probe(&state, &settings, primed + span));
}

#[test]
fn the_takeover_window_is_never_shorter_than_one_fence_second() {
    let tight = ResidentSettings {
        placement_lease_renew_interval: Duration::from_millis(100),
        placement_lease_duration: Duration::from_millis(500),
        placement_claim_grace: Duration::from_millis(200),
        placement_release_timeout: Duration::from_millis(300),
        call_timeout: Duration::from_secs(2),
        deactivate_timeout: Duration::from_secs(1),
        ..ResidentSettings::default()
    };
    assert_eq!(tight.validate(), Ok(()));
    // fence 的秒基数只有等满一整秒才能保证严格增长，所以不经握手的放行路径
    // 不能比一秒更短，哪怕配置把 lease_duration + claim_grace 压到 700ms。
    assert_eq!(takeover_window(&tight), Duration::from_secs(1));
    assert!(departed_hold(&tight) > FENCE_SECOND);
    assert_eq!(
        takeover_window(&settings()),
        Duration::from_secs(3) + Duration::from_secs(1)
    );
}

type AskFuture = Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>>;

/// 按脚本依次回复的假前任：把 `Dest::Node(predecessor)` 指向 fabric 自己的
/// `local_id`，让 `ask` 走本地分发而不需要真实网络或 gossip。
struct ScriptedRelease {
    calls: Arc<AtomicUsize>,
    script: Vec<ResidentReleaseOutcome>,
    /// 前任回报的 fence 高水位；接管方必须据此把自己的下一枚 fence 抬到它之上。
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
