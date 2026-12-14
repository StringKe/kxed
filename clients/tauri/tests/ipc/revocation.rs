//! 纯本机模式下 IPC 流的三种守卫结局：服务端撤销已有会话后一个复查间隔内关流，drain 发 `unavailable`，认证存储持续不可用发 `authentication_unavailable`。身份来自本机 `AuthPlugin` 的认证记录，不经登出。

use crate::support::{desktop, keychain, stream, until, Frames};
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, AuthSessions,
    LoginOptions, MemoryAuthStore, RevokeScope, StoredAuthSession, UnavailableCause,
};
use kxed_core::stream_guard::REVALIDATE_INTERVAL;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::HttpDrainSignal;
use kxed_runtime::procedure::{Credential, ProcedurePlugin};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// tokio 计时器的毫秒粒度加 `AuthPlugin` 合并同一会话复查的 50ms 窗口；上界仍是一个复查间隔。
pub(crate) const TIMER_SLACK: Duration = Duration::from_millis(60);

const SUBJECT: &str = "7";

/// 认证存储的开关：关掉后 validator 报存储不可用，与 SQL 存储断开时同一条错误路径。
#[derive(Clone, Default)]
struct Store(Arc<AtomicBool>);

impl AuthSessionValidator for Store {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        if self.0.load(Ordering::SeqCst) {
            return Err(AuthError::unavailable(UnavailableCause::ValidatorFailed));
        }
        Ok(true)
    }
}

async fn boot(store: &Store, drain: Option<HttpDrainSignal>) -> RunningPluginHarness {
    let mut harness = PluginHarness::new()
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), store.clone()))
        .plugin(ProcedurePlugin::new());
    if let Some(drain) = drain {
        harness = harness.state(drain);
    }
    harness.boot().await.unwrap()
}

/// 本机登录：在认证存储里签发一条会话，凭据只带它的 id，身份每次从记录还原。
async fn sign_in(
    running: &RunningPluginHarness,
    desktop: &kxed_tauri::Desktop,
) -> Arc<AuthSessions> {
    let guards = running
        .state::<AuthGuards>()
        .expect("AuthPlugin publishes its guards");
    let sessions = guards.get("user").expect("the default guard").clone();
    let issued = sessions
        .issue_token(AuthPrincipal::new(SUBJECT), LoginOptions::default())
        .await
        .unwrap();
    desktop.set_local_credential(Some(Credential {
        guard: issued.session.guard.clone(),
        auth_session: Arc::from(issued.session.id.as_str()),
        subject: Arc::from(SUBJECT),
        tenant: None,
    }));
    sessions
}

fn opened(
    desktop: &kxed_tauri::Desktop,
    name: &'static str,
) -> (Frames, tokio::task::JoinHandle<()>) {
    let frames: Frames = Arc::new(Mutex::new(Vec::new()));
    let running = {
        let desktop = desktop.clone();
        let frames = frames.clone();
        tokio::spawn(async move {
            stream(&desktop, name, "watch", &frames).await.unwrap();
        })
    };
    (frames, running)
}

fn only_error(frames: &Frames) -> String {
    let frames = frames.lock().unwrap();
    assert_eq!(frames.len(), 1, "{frames:?}");
    assert_eq!(frames[0]["kind"], "error", "{frames:?}");
    frames[0]["payload"]["error"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revoking_the_session_on_the_server_ends_a_local_stream_within_one_interval() {
    let store = Store::default();
    let mut near = boot(&store, None).await;
    let desktop = desktop(&near, &keychain());
    let sessions = sign_in(&near, &desktop).await;
    let (frames, running) = opened(&desktop, "test.local.watch");
    until(async || desktop.open_calls() == 1).await;

    let revoked = Instant::now();
    sessions.revoke(SUBJECT, RevokeScope::All).await.unwrap();
    running.await.unwrap();
    let lasted = revoked.elapsed();
    assert!(
        lasted < REVALIDATE_INTERVAL + TIMER_SLACK,
        "the stream outlived the revocation by {lasted:?}"
    );
    assert_eq!(only_error(&frames), "authentication_expired");
    near.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn drain_ends_a_local_stream_with_an_unavailable_frame() {
    let drain = HttpDrainSignal::default();
    let mut near = boot(&Store::default(), Some(drain.clone())).await;
    let desktop = desktop(&near, &keychain());
    let (frames, running) = opened(&desktop, "test.local.slow");
    until(async || !frames.lock().unwrap().is_empty()).await;
    drain.0.cancel();
    running.await.unwrap();
    let frames = frames.lock().unwrap().clone();
    let last = frames.last().unwrap();
    assert_eq!(
        (last["kind"].as_str(), last["payload"]["error"].as_str()),
        (Some("error"), Some("unavailable")),
        "{frames:?}"
    );
    assert!(
        frames[..frames.len() - 1]
            .iter()
            .all(|frame| frame["kind"] == "item"),
        "{frames:?}"
    );
    near.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unavailable_auth_store_ends_a_local_stream_with_authentication_unavailable() {
    let store = Store::default();
    let mut near = boot(&store, None).await;
    let desktop = desktop(&near, &keychain());
    sign_in(&near, &desktop).await;
    let (frames, running) = opened(&desktop, "test.local.watch");
    until(async || desktop.open_calls() == 1).await;
    store.0.store(true, Ordering::SeqCst);
    running.await.unwrap();
    assert_eq!(only_error(&frames), "authentication_unavailable");
    near.shutdown().await.unwrap();
}
