//! ClaimSet 的生命周期合同：`Cleared` 只在同一份放置代次里放行一次、过期即
//! 作废、并发冷激活不会重复发起握手，容量口径只算真正还活着的占位。

use super::*;
use crate::ResidentId;

const TTL: Duration = Duration::from_secs(4);

fn key(id: &str) -> ResidentKey {
    ResidentKey {
        kind: 40_800,
        id: ResidentId::new(id).expect("valid id"),
    }
}

fn stamp(epoch: u64, lease_generation: u64) -> ClaimStamp {
    ClaimStamp {
        epoch,
        lease_generation,
    }
}

fn started(admission: ClaimAdmission) -> u64 {
    match admission {
        ClaimAdmission::Started(round) => round,
        _ => panic!("expected a fresh handshake round"),
    }
}

#[tokio::test(start_paused = true)]
async fn a_cleared_claim_is_consumed_once_and_then_needs_a_new_handshake() {
    let claims = ClaimSet::new(4);
    let key = key("room-1");
    let now = Instant::now();
    let round = started(claims.begin(&key, stamp(7, 0), now, TTL));
    claims.mark_cleared(&key, round, stamp(7, 0), now + TTL);

    assert!(matches!(
        claims.begin(&key, stamp(7, 0), now, TTL),
        ClaimAdmission::Proceed
    ));
    // 消费之后 slot 还没装好：并发调用必须等待，不能自己再发起一轮握手。
    assert!(matches!(
        claims.begin(&key, stamp(7, 0), now, TTL),
        ClaimAdmission::Pending
    ));
    claims.finish(&key);
    assert_eq!(claims.len(), 0);
    started(claims.begin(&key, stamp(7, 0), now, TTL));
}

#[tokio::test(start_paused = true)]
async fn a_lease_lapse_invalidates_a_cleared_claim_even_when_the_epoch_never_changed() {
    let claims = ClaimSet::new(4);
    let key = key("room-1");
    let now = Instant::now();
    let round = started(claims.begin(&key, stamp(7, 0), now, TTL));
    claims.mark_cleared(&key, round, stamp(7, 0), now + TTL);

    // 冻结超过 lease_duration 后恢复：视图指纹可以完全没变，只有租约代次前进了，
    // 而这段时间里别的进程可能已经接管本机的实体。
    started(claims.begin(&key, stamp(7, 1), now, TTL));
}

#[tokio::test(start_paused = true)]
async fn an_expired_cleared_claim_does_not_admit_and_does_not_hold_the_budget() {
    let claims = ClaimSet::new(1);
    let cold = key("room-cold");
    let now = Instant::now();
    let round = started(claims.begin(&cold, stamp(7, 0), now, TTL));
    claims.mark_cleared(&cold, round, stamp(7, 0), now + TTL);

    // 调用方再也没回来：过期之后既不放行，也不能继续顶着有界的握手预算。
    let later = now + TTL + Duration::from_millis(1);
    started(claims.begin(&key("room-other"), stamp(7, 0), later, TTL));
    assert_eq!(claims.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_periodic_sweep_reclaims_abandoned_placeholders() {
    let claims = ClaimSet::new(64);
    let now = Instant::now();
    for index in 0..16 {
        let key = key(&format!("room-{index}"));
        let round = started(claims.begin(&key, stamp(7, 0), now, TTL));
        claims.mark_cleared(&key, round, stamp(7, 0), now + TTL);
    }
    assert_eq!(claims.len(), 16);
    claims.sweep(now + TTL - Duration::from_millis(1));
    assert_eq!(claims.len(), 16);
    claims.sweep(now + TTL);
    assert_eq!(claims.len(), 0);
}

#[tokio::test(start_paused = true)]
async fn the_handshake_budget_is_full_only_while_the_placeholders_are_still_live() {
    let claims = ClaimSet::new(2);
    let now = Instant::now();
    let first = key("room-1");
    let second = key("room-2");
    let first_round = started(claims.begin(&first, stamp(7, 0), now, TTL));
    claims.mark_cleared(&first, first_round, stamp(7, 0), now + TTL);
    let second_round = started(claims.begin(&second, stamp(7, 0), now, TTL));
    claims.mark_cleared(&second, second_round, stamp(7, 0), now + TTL);
    assert!(matches!(
        claims.begin(&key("room-3"), stamp(7, 0), now, TTL),
        ClaimAdmission::Full
    ));

    // 两条占位过期之后同一次 begin 就应该腾出位置，不需要等进程重启。
    started(claims.begin(&key("room-3"), stamp(7, 0), now + TTL, TTL));
}

#[tokio::test(start_paused = true)]
async fn a_full_set_does_not_rescan_before_the_earliest_expiry() {
    let claims = ClaimSet::new(2);
    let now = Instant::now();
    started(claims.begin(&key("room-1"), stamp(7, 0), now, TTL));
    started(claims.begin(&key("room-2"), stamp(7, 0), now, TTL));
    for index in 0..100 {
        let rejected = claims.begin(&key(&format!("cold-{index}")), stamp(7, 0), now, TTL);
        assert!(matches!(rejected, ClaimAdmission::Full));
    }
    assert_eq!(claims.scans(), 0, "占位都未到期，满载拒绝不该扫全表");

    let later = now + TTL;
    started(claims.begin(&key("room-3"), stamp(7, 0), later, TTL));
    assert_eq!(claims.scans(), 1);
}

#[tokio::test(start_paused = true)]
async fn an_in_flight_handshake_expires_and_stops_holding_the_key_hostage() {
    let claims = ClaimSet::new(4);
    let key = key("room-1");
    let now = Instant::now();
    started(claims.begin(&key, stamp(7, 0), now, TTL));
    // 握手任务被 runtime 丢弃或内部 panic：没有 TTL 时这个 key 永远拿 Pending。
    assert!(matches!(
        claims.begin(&key, stamp(7, 0), now + TTL - Duration::from_millis(1), TTL),
        ClaimAdmission::Pending
    ));
    started(claims.begin(&key, stamp(7, 0), now + TTL, TTL));

    claims.sweep(now + TTL + TTL);
    assert_eq!(claims.len(), 0, "过期的 InFlight 必须被周期清理回收");
}

#[tokio::test(start_paused = true)]
async fn a_late_conclusion_from_an_earlier_round_does_not_overwrite_the_current_one() {
    let claims = ClaimSet::new(4);
    let key = key("room-1");
    let now = Instant::now();
    let first = started(claims.begin(&key, stamp(7, 0), now, TTL));
    let later = now + TTL;
    let second = started(claims.begin(&key, stamp(7, 0), later, TTL));
    assert_ne!(first, second);

    claims.mark_cleared(&key, first, stamp(7, 0), later + TTL);
    assert!(matches!(
        claims.begin(&key, stamp(7, 0), later, TTL),
        ClaimAdmission::Pending
    ));
    claims.abandon(&key, first);
    assert_eq!(claims.len(), 1, "上一轮的放弃不能摘掉新一轮的 in-flight");

    claims.mark_cleared(&key, second, stamp(7, 0), later + TTL);
    assert!(matches!(
        claims.begin(&key, stamp(7, 0), later, TTL),
        ClaimAdmission::Proceed
    ));
}
