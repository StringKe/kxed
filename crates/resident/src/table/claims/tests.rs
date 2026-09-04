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

#[tokio::test(start_paused = true)]
async fn a_cleared_claim_is_consumed_once_and_then_needs_a_new_handshake() {
    let claims = ClaimSet::new(4);
    let key = key("room-1");
    let now = Instant::now();
    assert!(matches!(
        claims.begin(&key, stamp(7, 0), now, TTL),
        ClaimAdmission::Started
    ));
    claims.mark_cleared(&key, stamp(7, 0), now + TTL);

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
    assert!(matches!(
        claims.begin(&key, stamp(7, 0), now, TTL),
        ClaimAdmission::Started
    ));
}

#[tokio::test(start_paused = true)]
async fn a_lease_lapse_invalidates_a_cleared_claim_even_when_the_epoch_never_changed() {
    let claims = ClaimSet::new(4);
    let key = key("room-1");
    let now = Instant::now();
    assert!(matches!(
        claims.begin(&key, stamp(7, 0), now, TTL),
        ClaimAdmission::Started
    ));
    claims.mark_cleared(&key, stamp(7, 0), now + TTL);

    // 冻结超过 lease_ttl 后恢复：视图指纹可以完全没变，只有租约代次前进了，
    // 而这段时间里别的进程可能已经接管本机的实体。
    assert!(matches!(
        claims.begin(&key, stamp(7, 1), now, TTL),
        ClaimAdmission::Started
    ));
}

#[tokio::test(start_paused = true)]
async fn an_expired_cleared_claim_does_not_admit_and_does_not_hold_the_budget() {
    let claims = ClaimSet::new(1);
    let cold = key("room-cold");
    let now = Instant::now();
    assert!(matches!(
        claims.begin(&cold, stamp(7, 0), now, TTL),
        ClaimAdmission::Started
    ));
    claims.mark_cleared(&cold, stamp(7, 0), now + TTL);

    // 调用方再也没回来：过期之后既不放行，也不能继续顶着有界的握手预算。
    let later = now + TTL + Duration::from_millis(1);
    assert!(matches!(
        claims.begin(&key("room-other"), stamp(7, 0), later, TTL),
        ClaimAdmission::Started
    ));
    assert_eq!(claims.len(), 1);
    claims.sweep(later + TTL + Duration::from_millis(1));
    assert_eq!(claims.len(), 1, "InFlight 的握手不会被周期清理误删");
}

#[tokio::test(start_paused = true)]
async fn the_periodic_sweep_reclaims_abandoned_placeholders() {
    let claims = ClaimSet::new(64);
    let now = Instant::now();
    for index in 0..16 {
        let key = key(&format!("room-{index}"));
        assert!(matches!(
            claims.begin(&key, stamp(7, 0), now, TTL),
            ClaimAdmission::Started
        ));
        claims.mark_cleared(&key, stamp(7, 0), now + TTL);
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
    assert!(matches!(
        claims.begin(&first, stamp(7, 0), now, TTL),
        ClaimAdmission::Started
    ));
    claims.mark_cleared(&first, stamp(7, 0), now + TTL);
    assert!(matches!(
        claims.begin(&second, stamp(7, 0), now, TTL),
        ClaimAdmission::Started
    ));
    claims.mark_cleared(&second, stamp(7, 0), now + TTL);
    assert!(matches!(
        claims.begin(&key("room-3"), stamp(7, 0), now, TTL),
        ClaimAdmission::Full
    ));

    // 两条占位过期之后同一次 begin 就应该腾出位置，不需要等进程重启。
    assert!(matches!(
        claims.begin(&key("room-3"), stamp(7, 0), now + TTL, TTL),
        ClaimAdmission::Started
    ));
}
