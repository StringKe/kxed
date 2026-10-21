use super::rebind_fixtures::{gated, open, two_guards, FailingDelete, Gate};
use crate::stateful::RETRY_LIMIT;
use crate::{
    AuthError, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, LoginOptions, PasswordVerifier,
    UnavailableCause,
};
use argon2::{Argon2, PasswordHasher as _};
use kxed_core::SecretString;
use kxed_plugin_session::{
    MemorySessionStore, Session, SessionPlugin, SessionRecords, SessionStore,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 两个 guard 的改绑同时在飞而不是逐个执行；调用方在改绑途中被丢弃，两个 guard 仍都迁到新 ID，旧 ID 被删除。
#[tokio::test]
async fn a_cycle_dropped_while_rebinding_still_moves_every_guard_and_deletes_the_old_id() {
    let cookies = MemorySessionStore::new(16, 16);
    let gate = Gate::new();
    let admin_guard = AuthGuard::new("admin")
        .unwrap()
        .with_store(gated(&gate, 16), super::accepting())
        .with_sessions();
    let mut running = super::harness()
        .plugin(SessionPlugin::backend(cookies.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(gated(&gate, 16), super::accepting())
                .with_sessions()
                .guard(admin_guard),
        )
        .boot()
        .await
        .unwrap();
    let guards = running.state::<AuthGuards>().unwrap();
    let user = guards.get("user").unwrap().clone();
    let admin = guards.get("admin").unwrap().clone();
    let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);
    user.login(
        &session,
        AuthPrincipal::new("alice"),
        LoginOptions::default(),
    )
    .await
    .unwrap();
    admin
        .login(
            &session,
            AuthPrincipal::new("root"),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    let old = session.id().unwrap();

    gate.held.store(true, Ordering::SeqCst);
    let cycle = tokio::spawn({
        let (admin, session) = (admin.clone(), session.clone());
        async move { admin.cycle_session(&session).await }
    });
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while gate.entered.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the two guards were not rebound concurrently");
    cycle.abort();
    let _ = cycle.await;
    gate.open.close();

    let current = session.id().unwrap();
    assert_ne!(current, old);
    let records = SessionRecords::new(cookies.clone());
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while records.load(&old).await.unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the dropped cycle left the old cookie id in place");
    for guard in [&user, &admin] {
        let identity = guard
            .authenticate_session(&open(current, &cookies))
            .await
            .unwrap();
        assert!(
            identity.is_some(),
            "{} is not on the new cookie id",
            guard.guard()
        );
    }
    running.shutdown().await.unwrap();
}

/// user 改绑失败且旧 ID 删除失败时旧 cookie 仍能认证 user；故障期间的重试失败后两侧恢复，
/// 后续重试落定，旧 cookie 不再认证 user，admin 留在新 ID 上。
#[tokio::test]
async fn a_guard_left_on_an_undeletable_old_id_stops_authenticating_once_stores_recover() {
    let cookies = MemorySessionStore::new(16, 16);
    let delete_down = Arc::new(AtomicBool::new(false));
    let (user_gate, admin_gate) = (Gate::new(), Gate::new());
    let admin_guard = AuthGuard::new("admin")
        .unwrap()
        .with_store(gated(&admin_gate, 16), super::accepting())
        .with_sessions();
    let backend = FailingDelete {
        inner: cookies.clone(),
        down: delete_down.clone(),
        held: Arc::default(),
    };
    let mut running = super::harness()
        .plugin(SessionPlugin::backend(backend))
        .plugin(
            AuthPlugin::new()
                .with_store(gated(&user_gate, 16), super::accepting())
                .with_sessions()
                .guard(admin_guard),
        )
        .boot()
        .await
        .unwrap();
    let guards = running.state::<AuthGuards>().unwrap();
    let user = guards.get("user").unwrap().clone();
    let admin = guards.get("admin").unwrap().clone();
    let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);
    user.login(
        &session,
        AuthPrincipal::new("alice"),
        LoginOptions::default(),
    )
    .await
    .unwrap();
    admin
        .login(
            &session,
            AuthPrincipal::new("root"),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    let old = session.id().unwrap();

    user_gate.down.store(true, Ordering::SeqCst);
    delete_down.store(true, Ordering::SeqCst);
    let revokes = user_gate.revokes.load(Ordering::SeqCst);
    admin.cycle_session(&session).await.unwrap();
    let current = session.id().unwrap();
    assert_ne!(current, old);
    let stale = user.authenticate_session(&open(old, &cookies)).await;
    assert!(stale.unwrap().is_some());
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while user_gate.revokes.load(Ordering::SeqCst) == revokes {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("no retirement retry ran while the stores were down");

    user_gate.down.store(false, Ordering::SeqCst);
    delete_down.store(false, Ordering::SeqCst);
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while user
            .authenticate_session(&open(old, &cookies))
            .await
            .unwrap()
            .is_some()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the old cookie id still authenticates the guard whose rebind failed");
    let moved = admin.authenticate_session(&open(current, &cookies)).await;
    assert!(moved.unwrap().is_some());
    running.shutdown().await.unwrap();
}

/// user 改绑失败后 session 保存也失败、旧 ID 删除再失败时，轮换报错仍安排重试，
/// 存储恢复后旧 cookie 不再认证 user。
#[tokio::test]
async fn a_failed_save_after_a_failed_rebind_still_retires_the_old_id() {
    let mut fixture = two_guards(super::harness()).await;
    let (user, gate) = (fixture.user.clone(), fixture.user_gate.clone());
    let old = fixture.session.id().unwrap();

    for down in [&gate.down, &fixture.delete_down, &fixture.save_down] {
        down.store(true, Ordering::SeqCst);
    }
    let revokes = gate.revokes.load(Ordering::SeqCst);
    let cycled = fixture.admin.cycle_session(&fixture.session).await;
    assert_eq!(cycled, Err(AuthError::Unavailable));
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while gate.revokes.load(Ordering::SeqCst) == revokes {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("no retirement retry was scheduled after the session save failed");

    for down in [&gate.down, &fixture.delete_down, &fixture.save_down] {
        down.store(false, Ordering::SeqCst);
    }
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while user
            .authenticate_session(&open(old, &fixture.cookies))
            .await
            .unwrap()
            .is_some()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the old cookie id still authenticates the guard whose rebind failed");
    fixture.running.shutdown().await.unwrap();
}

/// 存储故障期间在飞的退避重试到上限后，超出的改绑失败不再登记重试而是计入 `cookie_store`，密码验证仍可用。
#[tokio::test]
async fn retirement_retries_beyond_the_limit_are_not_scheduled_and_password_verification_stays_available(
) {
    let excess = 3;
    let cycles = RETRY_LIMIT + excess;
    let cookies = MemorySessionStore::new(512, 512);
    let delete_down = Arc::new(AtomicBool::new(false));
    let (user_gate, admin_gate) = (Gate::new(), Gate::new());
    let admin_guard = AuthGuard::new("admin")
        .unwrap()
        .with_store(gated(&admin_gate, 256), super::accepting())
        .with_sessions();
    let backend = FailingDelete {
        inner: cookies.clone(),
        down: delete_down.clone(),
        held: Arc::default(),
    };
    let mut running = super::harness()
        .plugin(SessionPlugin::backend(backend))
        .plugin(
            AuthPlugin::new()
                .with_store(gated(&user_gate, 256), super::accepting())
                .with_sessions()
                .guard(admin_guard),
        )
        .boot()
        .await
        .unwrap();
    let guards = running.state::<AuthGuards>().unwrap();
    let user = guards.get("user").unwrap().clone();
    let admin = guards.get("admin").unwrap().clone();
    let mut sessions = Vec::new();
    for index in 0..cycles {
        let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);
        let alice = AuthPrincipal::new(format!("alice-{index}"));
        user.login(&session, alice, LoginOptions::default())
            .await
            .unwrap();
        let root = AuthPrincipal::new(format!("root-{index}"));
        admin
            .login(&session, root, LoginOptions::default())
            .await
            .unwrap();
        sessions.push(session);
    }

    user_gate.down.store(true, Ordering::SeqCst);
    delete_down.store(true, Ordering::SeqCst);
    let rejected = UnavailableCause::CookieStore.unavailable_total();
    for session in &sessions {
        admin.cycle_session(session).await.unwrap();
    }
    assert!(UnavailableCause::CookieStore.unavailable_total() - rejected >= excess as u64);

    let verifier = running.state::<PasswordVerifier>().unwrap();
    let hash = Argon2::default()
        .hash_password(b"correct horse")
        .unwrap()
        .to_string();
    let verified = verifier
        .verify(SecretString::from("correct horse"), hash)
        .await;
    assert_eq!(verified, Ok(true));
    running.shutdown().await.unwrap();
}
