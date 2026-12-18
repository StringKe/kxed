use super::super::sso_mesh_revocation::{
    active_resp, revoked_session_resp, revoked_ticket_resp, sample_claims,
};
use crate::livecell::fly::sso_revocation::FlySsoRevocationConfig;
use crate::livecell::fly::sso_stateless::mesh_revocation::{
    RevocationVerdict::{Active, Revoked},
    SpokeRevocationCache, SsoRevokedEvent,
};
use crate::livecell::fly::sso_stateless::{now_unix, StatelessSsoClaims};
use crate::proptest_support::Rng;
use futures_util::poll;
use kxed_core::testing::EVENT_LIMIT;
use std::collections::VecDeque;
use std::time::Duration;

#[tokio::test]
async fn cancelled_leaders_hand_the_check_to_the_next_waiter() {
    let mut rng = Rng::new(0x39bc_aa83);
    let config = FlySsoRevocationConfig::default().with_cache_ttl(Duration::ZERO);
    let cache = SpokeRevocationCache::new(&config);
    for case in 0..32 {
        let claims = sample_claims(&rng.ident(1, 18), &rng.ident(1, 18), -5);
        let cancellations = rng.range(1, 8);
        let mut queue = VecDeque::new();
        for _ in 0..cancellations {
            let mut call = Box::pin(cache.check_with(&claims, |_| std::future::pending()));
            assert!(poll!(call.as_mut()).is_pending());
            queue.push_back(call);
        }
        let revoked = rng.bool();
        let mut last = Box::pin(cache.check_with(&claims, |_| async {
            Ok(if revoked {
                revoked_session_resp()
            } else {
                active_resp()
            })
        }));
        assert!(poll!(last.as_mut()).is_pending());
        while let Some(leader) = queue.pop_front() {
            drop(leader);
            if let Some(next) = queue.front_mut() {
                assert!(poll!(next.as_mut()).is_pending(), "case {case}");
            }
        }
        let verdict = tokio::time::timeout(EVENT_LIMIT, last).await.unwrap();
        assert_eq!(
            verdict,
            if revoked { Revoked } else { Active },
            "case {case}"
        );
    }
}

#[tokio::test]
async fn revocations_only_affect_the_selected_device_or_issuance_window() {
    let now = now_unix().unwrap();
    let mut rng = Rng::new(0x8d08_abc1);
    for case in 0..32 {
        let cache = SpokeRevocationCache::new(&FlySsoRevocationConfig::default());
        let mut tickets = Vec::new();
        let watermark = now - rng.range(10, 3600) as i64;
        for user in ["alice", "bob"] {
            for device in ["desktop", "phone"] {
                for issued in [watermark - 1, watermark, watermark + 1] {
                    let claims =
                        StatelessSsoClaims::new(user, issued, now + 3600).with_session_id(device);
                    assert_eq!(
                        cache
                            .check_with(&claims, |_| async { Ok(active_resp()) })
                            .await,
                        Active
                    );
                    tickets.push((claims, false));
                }
            }
        }
        for step in 0..8 {
            let user = *rng.choose(&["alice", "bob"]);
            let device = *rng.choose(&["desktop", "phone"]);
            let cutoff = watermark + rng.range(0, 2) as i64 - 1;
            let by_device = rng.bool();
            cache.apply_push(if by_device {
                SsoRevokedEvent::SessionRevoked {
                    user_id: user.into(),
                    session_id: device.into(),
                    exp: now + 3600,
                }
            } else {
                SsoRevokedEvent::UserRevokedBefore {
                    user_id: user.into(),
                    revoked_before: cutoff,
                }
            });
            for (claims, revoked) in &mut tickets {
                let affected = if by_device {
                    claims.session_id.as_deref() == Some(device)
                } else {
                    claims.issued_at <= cutoff
                };
                *revoked |= claims.user_id == user && affected;
                let verdict = cache
                    .check_with(claims, |_| async { panic!("unexpected cache miss") })
                    .await;
                assert_eq!(
                    verdict,
                    if *revoked { Revoked } else { Active },
                    "case {case}, step {step}"
                );
            }
        }
    }
}

#[tokio::test]
async fn rejecting_one_ticket_does_not_revoke_its_replacement() {
    let mut rng = Rng::new(0xc869_dc6c);
    for case in 0..32 {
        let user = rng.ident(1, 24);
        let device = rng.ident(1, 24);
        let mut ticket = sample_claims(&user, &device, -3600);
        let cache = SpokeRevocationCache::new(&FlySsoRevocationConfig::default());
        assert_eq!(
            cache
                .check_with(&ticket, |_| async { Ok(revoked_ticket_resp()) })
                .await,
            Revoked
        );
        let mut replacement = ticket.clone();
        replacement.issued_at += rng.range(1, 3600) as i64;
        ticket.exp += rng.range(1, 1200) as i64;
        for _ in 0..8 {
            let (presented, expected) = if rng.bool() {
                (&replacement, Active)
            } else {
                (&ticket, Revoked)
            };
            let verdict = cache
                .check_with(presented, |_| async { Ok(active_resp()) })
                .await;
            assert_eq!(verdict, expected, "case {case}");
        }
    }
}
