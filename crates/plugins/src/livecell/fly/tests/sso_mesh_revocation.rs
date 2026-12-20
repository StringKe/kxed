use crate::livecell::fly::sso_revocation::{
    FlySsoRevocationConfig, SsoRevocationMode, SsoUnavailablePolicy,
};
use crate::livecell::fly::sso_stateless::mesh_revocation::{
    RevocationVerdict, SpokeRevocationCache, SsoCheckRevocationResponse, SsoRevokedEvent,
};
use crate::livecell::fly::sso_stateless::{now_unix, StatelessSsoClaims};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use RevocationVerdict::{Active, Revoked, Unavailable};

pub(super) fn active_resp() -> SsoCheckRevocationResponse {
    SsoCheckRevocationResponse {
        revoked: false,
        session_revoked: false,
    }
}

pub(super) fn revoked_ticket_resp() -> SsoCheckRevocationResponse {
    SsoCheckRevocationResponse {
        revoked: true,
        session_revoked: false,
    }
}

pub(super) fn revoked_session_resp() -> SsoCheckRevocationResponse {
    SsoCheckRevocationResponse {
        revoked: true,
        session_revoked: true,
    }
}

pub(super) fn sample_claims(
    user_id: &str,
    session_id: &str,
    iat_offset: i64,
) -> StatelessSsoClaims {
    let now = now_unix().expect("unix clock");
    StatelessSsoClaims::new(user_id, now + iat_offset, now + 3600).with_session_id(session_id)
}

#[tokio::test]
async fn spoke_cache_coalesces_concurrent_checks_and_caches_within_ttl() {
    let cache = Arc::new(SpokeRevocationCache::new(
        &FlySsoRevocationConfig::default().with_cache_ttl(Duration::from_secs(15)),
    ));
    let calls = Arc::new(AtomicUsize::new(0));
    let claims = sample_claims("u1", "s1", -5);

    let mut handles = Vec::new();
    for _ in 0..6 {
        let cache = Arc::clone(&cache);
        let calls = Arc::clone(&calls);
        let claims = claims.clone();
        handles.push(tokio::spawn(async move {
            cache
                .check_with(&claims, |_| {
                    let calls = Arc::clone(&calls);
                    async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        tokio::task::yield_now().await;
                        Ok(active_resp())
                    }
                })
                .await
        }));
    }
    for handle in handles {
        assert_eq!(handle.await.expect("join"), Active);
    }
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "concurrent misses must coalesce"
    );

    // 命中 15s 内存缓存，不再发起 RPC
    let cached = cache
        .check_with(&claims, |_| {
            let calls = Arc::clone(&calls);
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(revoked_session_resp())
            }
        })
        .await;
    assert_eq!(cached, Active);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn push_session_revoked_evicts_only_target_device_immediately() {
    let cache = SpokeRevocationCache::new(
        &FlySsoRevocationConfig::default().with_cache_ttl(Duration::from_secs(60)),
    );
    let dev_a = sample_claims("u1", "dev-a", -5);
    let dev_b = sample_claims("u1", "dev-b", -5);

    assert_eq!(
        cache
            .check_with(&dev_a, |_| async { Ok(active_resp()) })
            .await,
        Active
    );
    assert_eq!(
        cache
            .check_with(&dev_b, |_| async { Ok(active_resp()) })
            .await,
        Active
    );

    cache.apply_push(SsoRevokedEvent::SessionRevoked {
        user_id: "u1".to_owned(),
        session_id: "dev-a".to_owned(),
        exp: dev_a.exp,
    });

    assert_eq!(
        cache
            .check_with(&dev_a, |_| async { Ok(active_resp()) })
            .await,
        Revoked,
        "revoked device A must be rejected immediately"
    );
    assert_eq!(
        cache
            .check_with(&dev_b, |_| async { Ok(revoked_session_resp()) })
            .await,
        Active,
        "device B must stay active in cache"
    );
}

#[tokio::test]
async fn push_user_revoked_before_rejects_old_tokens_and_allows_new_ones() {
    let cache = SpokeRevocationCache::new(
        &FlySsoRevocationConfig::default().with_cache_ttl(Duration::from_secs(60)),
    );
    let old_token = sample_claims("u2", "s-old", -30);
    let new_token = sample_claims("u2", "s-new", 5);
    let water = old_token.issued_at + 10;

    assert_eq!(
        cache
            .check_with(&old_token, |_| async { Ok(active_resp()) })
            .await,
        Active
    );

    cache.apply_push(SsoRevokedEvent::UserRevokedBefore {
        user_id: "u2".to_owned(),
        revoked_before: water,
    });

    assert_eq!(
        cache
            .check_with(&old_token, |_| async { Ok(active_resp()) })
            .await,
        Revoked
    );
    assert_eq!(
        cache
            .check_with(&new_token, |_| async { Ok(active_resp()) })
            .await,
        Active
    );
}

/// fail_closed 下 Hub 失联要与吊销区分开，否则 Spoke 会清 Cookie 跳回 Hub，Hub 认得会话又签回来。
#[tokio::test]
async fn an_unreachable_hub_is_unavailable_not_revoked_unless_fail_open() {
    let closed_cfg = FlySsoRevocationConfig::default().with_cache_ttl(Duration::from_secs(0));
    assert_eq!(closed_cfg.mode, SsoRevocationMode::Auto);
    assert_eq!(
        closed_cfg.on_hub_unavailable,
        SsoUnavailablePolicy::FailClosed
    );
    let closed = Arc::new(SpokeRevocationCache::new(&closed_cfg));
    let claims = sample_claims("u3", "s3", -5);

    let mut waiters = Vec::new();
    for _ in 0..3 {
        let closed = Arc::clone(&closed);
        let claims = claims.clone();
        waiters.push(tokio::spawn(async move {
            closed
                .check_with(&claims, |_| async {
                    tokio::task::yield_now().await;
                    Err("hub unreachable".to_owned())
                })
                .await
        }));
    }
    for waiter in waiters {
        assert_eq!(waiter.await.expect("join"), Unavailable);
    }
    assert_eq!(
        closed
            .check_with(&claims, |_| async { Ok(active_resp()) })
            .await,
        Active,
        "an unreachable Hub must not leave a revocation behind"
    );

    let open = SpokeRevocationCache::new(
        &FlySsoRevocationConfig::default()
            .with_cache_ttl(Duration::from_secs(0))
            .with_on_hub_unavailable(SsoUnavailablePolicy::FailOpen),
    );
    assert_eq!(
        open.check_with(&claims, |_| async { Err("hub unreachable".to_owned()) })
            .await,
        Active,
        "explicit fail_open allows when Hub is unreachable"
    );
}

/// 发起一次停在 Hub 调用里的校验，等它确实进入调用后返回句柄。
async fn start_stuck_check(
    cache: &Arc<SpokeRevocationCache>,
    claims: &StatelessSsoClaims,
) -> tokio::task::JoinHandle<RevocationVerdict> {
    let entered = Arc::new(tokio::sync::Notify::new());
    let initiator = {
        let (cache, claims, entered) = (Arc::clone(cache), claims.clone(), Arc::clone(&entered));
        tokio::spawn(async move {
            cache
                .check_with(&claims, |_| async move {
                    entered.notify_one();
                    std::future::pending().await
                })
                .await
        })
    };
    entered.notified().await;
    initiator
}

#[tokio::test]
async fn a_cancelled_check_does_not_leave_the_user_failing_closed() {
    let cache = Arc::new(SpokeRevocationCache::new(
        &FlySsoRevocationConfig::default().with_cache_ttl(Duration::from_secs(0)),
    ));
    let claims = sample_claims("u1", "s1", -5);

    // 客户端断开取消了发起方，之后同一票据的校验要重新问 Hub，而不是永远 fail-closed。
    let initiator = start_stuck_check(&cache, &claims).await;
    initiator.abort();
    assert!(initiator.await.expect_err("aborted").is_cancelled());
    assert_eq!(
        cache
            .check_with(&claims, |_| async { Ok(active_resp()) })
            .await,
        Active
    );

    // 发起方被取消时已在等待的请求，接手重新发起，拿到真实结论。
    let initiator = start_stuck_check(&cache, &claims).await;
    let waiter = {
        let (cache, claims) = (Arc::clone(&cache), claims.clone());
        tokio::spawn(async move {
            cache
                .check_with(&claims, |_| async { Ok(revoked_session_resp()) })
                .await
        })
    };
    tokio::task::yield_now().await;
    initiator.abort();
    assert_eq!(waiter.await.expect("join"), Revoked);
}

#[tokio::test]
async fn ticket_only_revocation_does_not_poison_session_id_for_reissued_cookie() {
    let cache = SpokeRevocationCache::new(
        &FlySsoRevocationConfig::default().with_cache_ttl(Duration::from_secs(60)),
    );
    let stale_ticket = sample_claims("u-loop", "same-sid", -60);
    let reissued_ticket = sample_claims("u-loop", "same-sid", 0);

    // Hub 因旧票据（如 issued_at <= sso_revoked_before）拒签但未销毁 sid：只缓存该旧票据，不封禁 sid。
    assert_eq!(
        cache
            .check_with(&stale_ticket, |_| async { Ok(revoked_ticket_resp()) })
            .await,
        Revoked
    );
    assert_eq!(
        cache
            .check_with(&stale_ticket, |_| async { Ok(active_resp()) })
            .await,
        Revoked,
        "stale ticket stays cached as revoked within cache TTL"
    );
    assert_eq!(
        cache
            .check_with(&reissued_ticket, |_| async { Ok(active_resp()) })
            .await,
        Active,
        "Hub-reissued cookie with newer issued_at under same sid must not trigger a redirect loop"
    );
}

#[cfg(feature = "mesh")]
#[tokio::test(flavor = "multi_thread")]
async fn hub_revocation_broadcaster_invalidates_three_same_slug_spokes_and_skips_draining() {
    use crate::livecell::fly::sso_stateless::mesh_revocation::wire::{
        build_spoke_hook, HubRevocationBroadcaster,
    };
    use crate::livecell::fly::sso_stateless::mesh_revocation::{
        SsoCheckRevocationRequest, MESH_METHOD_SSO_CHECK_REVOCATION,
    };
    use crate::mesh::client::MeshRuntime;
    use crate::mesh::plugin::MeshHandlerRegistrar;
    use crate::mesh::{AppCtxMesh, MeshConfig, MeshPeerConfig, MeshPlugin};
    use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
    use kxed_core::{AppCtx, SecretString};
    use std::sync::Weak;
    use std::time::Instant;

    const PSK: &str = "0123456789abcdef0123456789abcdef";

    let hub_cfg = MeshConfig {
        enabled: true,
        bind: Some("127.0.0.1:0".to_owned()),
        psk: Some(SecretString::from(PSK.to_owned())),
        instance_id: Some("gw-hub-1".to_owned()),
        heartbeat_interval: Duration::from_millis(200),
        reconnect_backoff: Duration::from_millis(50),
        ..MeshConfig::default()
    };

    let mut hub_harness = PluginHarness::new()
        .config_override("app.slug", "gw_hub")
        .plugin(MeshPlugin::new().with_config(hub_cfg))
        .boot()
        .await
        .expect("boot hub harness");
    let hub_ctx = AppCtx::new(hub_harness.app_state());
    let hub_addr = hub_ctx.mesh().bound_addr().expect("hub bound");
    let hub_reg = hub_harness
        .require_state::<MeshHandlerRegistrar>()
        .expect("hub registrar");
    let hub_rt = hub_harness
        .require_state::<MeshRuntime>()
        .expect("hub mesh runtime");

    hub_reg.register_call(
        MESH_METHOD_SSO_CHECK_REVOCATION,
        |_caller, _req: SsoCheckRevocationRequest| async move { Ok(active_resp()) },
    );

    let broadcaster = HubRevocationBroadcaster::new(hub_rt, hub_ctx.clone());
    let rev_cfg = FlySsoRevocationConfig::default().with_cache_ttl(Duration::from_secs(60));

    let mut spoke_harnesses = Vec::new();
    let mut spoke_ctxs = Vec::new();
    let mut spoke_hooks = Vec::new();

    for idx in 1..=3 {
        let mut cfg = MeshConfig {
            enabled: true,
            psk: Some(SecretString::from(PSK.to_owned())),
            instance_id: Some(format!("gw-sso-{idx}")),
            heartbeat_interval: Duration::from_millis(200),
            reconnect_backoff: Duration::from_millis(50),
            ..MeshConfig::default()
        };
        cfg.peers.insert(
            "gw_hub".to_owned(),
            MeshPeerConfig::new(vec![format!("ws://{hub_addr}/_mesh/v1")]),
        );

        let harness = PluginHarness::new()
            .config_override("app.slug", "gw_spoke")
            .plugin(MeshPlugin::new().with_config(cfg))
            .boot()
            .await
            .expect("boot spoke harness");
        let ctx = AppCtx::new(harness.app_state());
        let rt = harness
            .require_state::<MeshRuntime>()
            .expect("spoke mesh runtime");
        let reg = harness
            .require_state::<MeshHandlerRegistrar>()
            .expect("spoke registrar");
        let hook = build_spoke_hook(
            rt,
            ctx.clone(),
            "gw_hub".to_owned(),
            &rev_cfg,
            Some(&reg),
            Weak::new(),
        );

        spoke_harnesses.push(harness);
        spoke_ctxs.push(ctx);
        spoke_hooks.push(hook);
    }

    let deadline = Instant::now() + EVENT_LIMIT;
    while hub_ctx
        .mesh()
        .peers()
        .iter()
        .filter(|p| p.slug == "gw_spoke" && !p.draining)
        .count()
        < 3
        || !spoke_ctxs.iter().all(|ctx| {
            ctx.mesh()
                .peers()
                .iter()
                .any(|p| p.slug == "gw_hub" && !p.draining)
        })
    {
        assert!(Instant::now() < deadline, "timed out waiting for 3 spokes");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let claims_1 = sample_claims("u-multi-1", "sid-1", -5);
    let claims_2 = sample_claims("u-multi-2", "sid-2", -5);

    // 预热全部 3 副本的本地 Active 缓存
    for hook in &spoke_hooks {
        assert_eq!((hook.0)(&claims_1).await, Active);
        assert_eq!((hook.0)(&claims_2).await, Active);
    }

    // 1. 全部 3 个同 slug 副本健康 -> Hub 广播吊销同时实时失效全部 3 副本
    broadcaster.broadcast(SsoRevokedEvent::SessionRevoked {
        user_id: "u-multi-1".to_owned(),
        session_id: "sid-1".to_owned(),
        exp: claims_1.exp,
    });

    let deadline = Instant::now() + EVENT_LIMIT;
    for (idx, hook) in spoke_hooks.iter().enumerate() {
        while (hook.0)(&claims_1).await != Revoked {
            assert!(
                Instant::now() < deadline,
                "spoke #{idx} did not receive SSO revocation push"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    // 2. 第 3 副本进入 draining -> 再次广播吊销仅失效前 2 个健康副本并跳过 draining 副本
    spoke_ctxs[2].mesh().begin_drain();
    let deadline = Instant::now() + EVENT_LIMIT;
    while !hub_ctx
        .mesh()
        .peers()
        .iter()
        .any(|p| p.slug == "gw_spoke" && p.instance_id == "gw-sso-3" && p.draining)
    {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for gw-sso-3 draining"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    broadcaster.broadcast(SsoRevokedEvent::SessionRevoked {
        user_id: "u-multi-2".to_owned(),
        session_id: "sid-2".to_owned(),
        exp: claims_2.exp,
    });

    let deadline = Instant::now() + EVENT_LIMIT;
    for (idx, hook) in spoke_hooks.iter().take(2).enumerate() {
        while (hook.0)(&claims_2).await != Revoked {
            assert!(
                Instant::now() < deadline,
                "healthy spoke #{idx} did not receive SSO revocation push"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    // 给一点观测窗口确认 draining 副本确实未被推送
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        (spoke_hooks[2].0)(&claims_2).await,
        Active,
        "draining spoke must be skipped by HubRevocationBroadcaster"
    );

    for mut h in spoke_harnesses {
        let _ = h.shutdown().await;
    }
    let _ = hub_harness.shutdown().await;
}
