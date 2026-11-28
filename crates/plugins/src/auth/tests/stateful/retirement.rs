use super::rebind_fixtures::two_guards;
use crate::auth::stateful::RETRY_LIMIT;
use crate::auth::{AuthError, AuthMetrics, AuthStore, AuthStoreOrigin, UnavailableCause};
use crate::session::{SessionKey, SessionRecords, SessionStore};
use kxed_core::plugin::LifecyclePhase;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// 改绑在途时调用方被丢弃并随后停机：`drain` 等待改绑与前序 ID 删除完成后再返回。
#[tokio::test]
async fn shutdown_waits_for_a_rebind_whose_caller_was_dropped() {
    let fixture = two_guards(super::harness()).await;
    let gate = fixture.user_gate.clone();
    let stop = fixture.admin.stop_token().unwrap();
    let old = fixture.session.id().unwrap();
    let record = fixture
        .session
        .get::<String>("kxed.auth.user")
        .await
        .unwrap()
        .unwrap();
    gate.held.store(true, Ordering::SeqCst);
    let cycle = tokio::spawn({
        let (admin, session) = (fixture.admin.clone(), fixture.session.clone());
        async move { admin.cycle_session(&session).await }
    });
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while gate.entered.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the user rebind did not start");
    cycle.abort();
    let _ = cycle.await;

    let mut running = fixture.running;
    let lifecycle = running.lifecycle();
    let records = SessionRecords::new(fixture.cookies.clone());
    let stopping = tokio::spawn(async move {
        let stopped = running.shutdown().await;
        // 返回时前序 ID 已删除，证明 drain 已等待改绑完成。
        let retired = records.load(&old).await.unwrap().is_none();
        (stopped, retired)
    });
    // 改绑停在闸门前；放行前要见到 auth 已收到停止信号、管理器仍在 drain 且停机没有返回，即 drain 正在等这次改绑。
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, stop.cancelled())
        .await
        .expect("shutdown did not reach the auth drain");
    assert_eq!(lifecycle.phase(), LifecyclePhase::Draining);
    assert!(
        !stopping.is_finished(),
        "shutdown returned while the rebind was still held"
    );
    gate.open.close();
    let (stopped, retired) = stopping.await.unwrap();
    stopped.unwrap();
    assert!(
        retired,
        "shutdown returned before the rebind retired the old id"
    );

    let current = fixture.session.id().unwrap();
    assert_ne!(current, old);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let stored = fixture.user_store.load(&record, now, false).await.unwrap();
    // 认证记录只存 cookie id 的摘要，读到存储也拼不出 cookie。
    let cookie_id = stored.unwrap().cookie_id.unwrap();
    assert_eq!(cookie_id, SessionKey::of(&current).to_string());
    assert_ne!(cookie_id, current.to_string());
}

/// 插件停机后改绑任务登记失败：轮换按 `cookie_store` 返回 503，前序 ID 保留不删。
#[tokio::test]
async fn a_cycle_after_shutdown_is_refused_as_unavailable_and_keeps_the_old_id() {
    let mut fixture = two_guards(super::harness()).await;
    let old = fixture.session.id().unwrap();
    fixture.running.shutdown().await.unwrap();

    let failures = UnavailableCause::CookieStore.unavailable_total();
    let cycled = fixture.admin.cycle_session(&fixture.session).await;
    assert_eq!(cycled, Err(AuthError::Unavailable));
    assert!(UnavailableCause::CookieStore.unavailable_total() > failures);
    let records = SessionRecords::new(fixture.cookies.clone());
    assert!(records.load(&old).await.unwrap().is_some());
}

/// `drain` 中止在途的前序 ID 退役重试时，与重试耗尽同样计入 `cookie_store`。
#[tokio::test]
async fn a_retirement_retry_abandoned_at_shutdown_counts_as_a_cookie_store_failure() {
    let mut fixture = two_guards(super::harness()).await;
    let gate = fixture.user_gate.clone();
    gate.down.store(true, Ordering::SeqCst);
    fixture.delete_down.store(true, Ordering::SeqCst);
    let revokes = gate.revokes.load(Ordering::SeqCst);
    fixture.admin.cycle_session(&fixture.session).await.unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while gate.revokes.load(Ordering::SeqCst) == revokes {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("no retirement retry ran while the stores were down");

    let failures = UnavailableCause::CookieStore.unavailable_total();
    fixture.running.shutdown().await.unwrap();
    assert!(UnavailableCause::CookieStore.unavailable_total() > failures);
}

/// 前序 ID 退役重试内认证存储超时计入 `source="background"`，不混入请求路径。
#[tokio::test]
async fn a_store_timeout_inside_the_retirement_retry_counts_as_background() {
    let harness = super::harness().config_override("auth.stateful.operation_timeout", "1s");
    let mut fixture = two_guards(harness).await;
    let metrics = fixture.running.state::<AuthMetrics>().unwrap();
    let gate = fixture.user_gate.clone();
    for down in [&gate.down, &gate.revoke_held, &fixture.delete_down] {
        down.store(true, Ordering::SeqCst);
    }
    fixture.admin.cycle_session(&fixture.session).await.unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while metrics.store_timeout_total("user", AuthStoreOrigin::Background) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the hung revoke inside the retry was not counted as a background timeout");
    assert_eq!(
        metrics.store_timeout_total("user", AuthStoreOrigin::Request),
        0
    );
    fixture.running.shutdown().await.unwrap();
}

/// start_paused 下的虚拟时间，紧贴重试总时限 60s，远短于 backend_timeout 5m。
const PAST_RETRY_WINDOW: Duration = Duration::from_secs(61);

/// 前序 ID 删除挂起时，重试在 60s 总窗口内放弃并归还并发槽位，与重试耗尽同样计入 `cookie_store`。
#[tokio::test(start_paused = true)]
async fn a_retirement_retry_against_a_hung_delete_gives_up_within_the_window() {
    let harness = super::harness().config_override("session.backend_timeout", "5m");
    let mut fixture = two_guards(harness).await;
    fixture.user_gate.down.store(true, Ordering::SeqCst);
    fixture.delete_down.store(true, Ordering::SeqCst);
    fixture.admin.cycle_session(&fixture.session).await.unwrap();
    assert_eq!(fixture.admin.idle_retry_slots(), RETRY_LIMIT - 1);
    fixture.delete_down.store(false, Ordering::SeqCst);
    fixture.delete_held.store(true, Ordering::SeqCst);

    let failures = UnavailableCause::CookieStore.unavailable_total();
    tokio::time::timeout(PAST_RETRY_WINDOW, async {
        while fixture.admin.idle_retry_slots() < RETRY_LIMIT {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the retry against a hung delete outlived the 60s window");
    assert!(UnavailableCause::CookieStore.unavailable_total() > failures);
    fixture.running.shutdown().await.unwrap();
}

/// 重试时 stranded 记录已改绑到其他 cookie ID 即视为落定，不撤销这条仍有效的登录。
#[tokio::test(start_paused = true)]
async fn a_retirement_retry_leaves_a_record_already_rebound_to_another_cookie_id() {
    let mut fixture = two_guards(super::harness()).await;
    let (gate, store) = (fixture.user_gate.clone(), fixture.user_store.clone());
    let old = SessionKey::of(&fixture.session.id().unwrap()).to_string();
    let record = fixture
        .session
        .get::<String>("kxed.auth.user")
        .await
        .unwrap()
        .unwrap();
    gate.down.store(true, Ordering::SeqCst);
    fixture.delete_down.store(true, Ordering::SeqCst);
    fixture.admin.cycle_session(&fixture.session).await.unwrap();
    assert_eq!(fixture.admin.idle_retry_slots(), RETRY_LIMIT - 1);

    gate.down.store(false, Ordering::SeqCst);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    assert!(store.rebind(&record, &old, "elsewhere", now).await.unwrap());
    let revokes = gate.revokes.load(Ordering::SeqCst);
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while fixture.admin.idle_retry_slots() < RETRY_LIMIT {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the retry did not settle once the record moved to another cookie id");
    assert_eq!(gate.revokes.load(Ordering::SeqCst), revokes);
    assert!(store.load(&record, now, false).await.unwrap().is_some());
    fixture.running.shutdown().await.unwrap();
}
