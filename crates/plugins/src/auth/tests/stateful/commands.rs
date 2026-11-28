use crate::auth::{
    AuthAudit, AuthError, AuthPlugin, AuthPrincipal, AuthSessions, AuthStore, LoginOptions,
    LoginPolicy, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed_core::command::{command_registrations, Output, ParsedArgs, MAX_RUN_ROWS};
use kxed_core::{AppCtx, AppErr, StatusCode};
use serde_json::json;
use std::sync::{Arc, Mutex};

/// 记录仍在内存里，但按共享存储报告作用域：等价于命令进程与服务进程连着同一个库。
struct Shared(MemoryAuthStore, Prunes);

impl Shared {
    fn new() -> Self {
        Self(MemoryAuthStore::new(16).unwrap(), Prunes::default())
    }
}

/// 记下每次 prune 的上限；`full` 为 `Some(n)` 时前 n 次报告删满，之后报告 0 条，不碰内存里的记录。
#[derive(Clone, Default)]
struct Prunes {
    limits: Arc<Mutex<Vec<usize>>>,
    full: Option<usize>,
}

impl AuthStore for Shared {
    async fn health(&self) -> Result<(), AuthError> {
        self.0.health().await
    }
    async fn issue(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        self.0.issue(session, policy, limit, audit).await
    }
    async fn replace(
        &self,
        current: &str,
        session: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        self.0.replace(current, session, audit).await
    }
    async fn rebind(&self, id: &str, from: &str, to: &str, now: i64) -> Result<bool, AuthError> {
        self.0.rebind(id, from, to, now).await
    }
    async fn load(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        self.0.load(id, now, touch).await
    }
    async fn list(&self, subject: &str, now: i64) -> Result<Vec<StoredAuthSession>, AuthError> {
        self.0.list(subject, now).await
    }
    async fn revoke(
        &self,
        subject: &str,
        scope: RevokeScope,
        audit: &AuthAudit,
    ) -> Result<u64, AuthError> {
        self.0.revoke(subject, scope, audit).await
    }
    async fn prune(&self, now: i64, limit: usize) -> Result<u64, AuthError> {
        let calls = {
            let mut limits = self.1.limits.lock().unwrap();
            limits.push(limit);
            limits.len()
        };
        match self.1.full {
            Some(full) if calls <= full => Ok(limit as u64),
            Some(_) => Ok(0),
            None => self.0.prune(now, limit).await,
        }
    }
}

/// 与分发器同一次序：`check` 通过后才执行命令体。
async fn run(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Result<Output, AppErr> {
    let registration = command_registrations()
        .into_iter()
        .find(|registration| registration.path == path)
        .unwrap_or_else(|| panic!("{path:?} is declared"));
    let parsed = (registration.parse)(args).unwrap();
    (registration.check)(&*parsed, ctx).await?;
    (registration.run)(parsed, ctx.clone()).await
}

/// 只执行 `check`：分发器在确认提示之前看到的结局。
async fn check(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Result<(), AppErr> {
    let registration = command_registrations()
        .into_iter()
        .find(|registration| registration.path == path)
        .unwrap_or_else(|| panic!("{path:?} is declared"));
    let parsed = (registration.parse)(args).unwrap();
    (registration.check)(&*parsed, ctx).await
}

fn subject(name: &str) -> ParsedArgs {
    let mut args = ParsedArgs::new();
    args.push("subject", name);
    args
}

#[tokio::test]
async fn sessions_and_revoke_act_on_one_subject_in_a_shared_store() {
    let mut running = super::harness()
        .plugin(AuthPlugin::new().with_store(Shared::new(), super::accepting()))
        .boot()
        .await
        .unwrap();
    let sessions = running.require_state::<AuthSessions>().unwrap();
    for (subject, device) in [("alice", "laptop"), ("alice", "phone"), ("bob", "phone")] {
        let options = LoginOptions {
            device: device.to_owned(),
            ..LoginOptions::default()
        };
        sessions
            .issue_token(AuthPrincipal::new(subject), options)
            .await
            .unwrap();
    }
    let ctx = running.app().clone();
    let listed = run(&ctx, &["auth", "session", "list"], &subject("alice"))
        .await
        .unwrap();
    assert_eq!(listed.to_json().as_array().unwrap().len(), 2);

    let mut phone = subject("alice");
    phone.push("device", "phone");
    let revoked = run(&ctx, &["auth", "session", "revoke"], &phone)
        .await
        .unwrap();
    assert_eq!(revoked.to_json(), json!({ "revoked": 1 }));
    let left = run(&ctx, &["auth", "session", "list"], &subject("alice"))
        .await
        .unwrap()
        .to_json();
    assert_eq!(left.as_array().unwrap().len(), 1);
    assert_eq!(left[0]["device"], json!("laptop"));
    assert!(left[0]["expires_at_ms"].is_u64());
    let bob = run(&ctx, &["auth", "session", "list"], &subject("bob"))
        .await
        .unwrap();
    assert_eq!(bob.to_json().as_array().unwrap().len(), 1);

    // 写错的 guard 在 `check` 里就结束：确认提示之前，一条记录都没有撤销。
    let mut mistyped = subject("bob");
    mistyped.push("guard", "amdin");
    let error = check(&ctx, &["auth", "session", "revoke"], &mistyped)
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some(kxed_core::command::USAGE_CODE));
    assert!(
        error.to_string().contains("amdin is not declared"),
        "{error}"
    );
    assert!(error.to_string().contains("declared: "), "{error}");
    let bob = run(&ctx, &["auth", "session", "list"], &subject("bob"))
        .await
        .unwrap();
    assert_eq!(bob.to_json().as_array().unwrap().len(), 1);
    running.shutdown().await.unwrap();
}

/// 进程内存里的记录只属于服务进程，命令进程读到的是自己的空存储，所以以 503 拒绝（退出 69）。
#[tokio::test]
async fn a_process_local_store_is_refused() {
    let mut running = super::harness()
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), super::accepting()))
        .boot()
        .await
        .unwrap();
    let error = run(
        running.app(),
        &["auth", "session", "prune"],
        &ParsedArgs::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(error.to_string().contains("process memory"), "{error}");
    running.shutdown().await.unwrap();
}

/// 与 `task dead purge --all` 同一约定：没有页长参数，一次至多清 `MAX_RUN_ROWS` 条，清满时 `more` 为 true 并说明重跑同一条命令。
#[tokio::test]
async fn prune_reports_more_only_when_a_run_reaches_the_row_bound() {
    let mut running = super::harness()
        .plugin(AuthPlugin::new().with_store(Shared::new(), super::accepting()))
        .boot()
        .await
        .unwrap();
    let nothing = run(
        running.app(),
        &["auth", "session", "prune"],
        &ParsedArgs::new(),
    )
    .await
    .unwrap();
    assert_eq!(nothing.to_json(), json!({ "pruned": 0, "more": false }));
    running.shutdown().await.unwrap();

    let bound = u64::try_from(MAX_RUN_ROWS).unwrap();
    let below = crate::auth::commands::pruned_outcome(bound - 1);
    assert!(below.notes().is_empty());
    assert_eq!(
        Output::from(below).to_json(),
        json!({ "pruned": bound - 1, "more": false })
    );
    let reached = crate::auth::commands::pruned_outcome(bound);
    assert!(
        reached.notes()[0].contains("run the same command again"),
        "{:?}",
        reached.notes()
    );
    assert_eq!(
        Output::from(reached).to_json(),
        json!({ "pruned": bound, "more": true })
    );
}

/// 命令按 `cleanup_batch_size` 分块，每块一次 store 调用：块块删满时停在 `MAX_RUN_ROWS`，某块不满时立即停下。
#[tokio::test]
async fn prune_runs_in_cleanup_batches_up_to_the_row_bound() {
    let batch = MAX_RUN_ROWS * 2 / 5;
    let tail = MAX_RUN_ROWS - 2 * batch;
    for (full, limits, more) in [
        (usize::MAX, vec![batch, batch, tail], true),
        (1, vec![batch, batch], false),
    ] {
        let prunes = Prunes {
            full: Some(full),
            ..Prunes::default()
        };
        let store = Shared(MemoryAuthStore::new(16).unwrap(), prunes.clone());
        let mut running = super::harness()
            .config_override("auth.stateful.cleanup_batch_size", batch)
            .plugin(AuthPlugin::new().with_store(store, super::accepting()))
            .boot()
            .await
            .unwrap();
        let pruned = run(
            running.app(),
            &["auth", "session", "prune"],
            &ParsedArgs::new(),
        )
        .await
        .unwrap()
        .to_json();
        running.shutdown().await.unwrap();
        assert_eq!(*prunes.limits.lock().unwrap(), limits);
        assert_eq!(pruned["more"], json!(more), "{pruned}");
        let deleted = if more { MAX_RUN_ROWS } else { batch };
        assert_eq!(pruned["pruned"], json!(deleted), "{pruned}");
    }
}

/// 缺登记是 422 加稳定 code（退出 1），与名字写错的 64 分开。
#[tokio::test]
async fn missing_registrations_have_stable_codes() {
    let bare = AppCtx::new(kxed_core::plugin::AppState::default());
    let error = run(&bare, &["auth", "session", "list"], &subject("alice"))
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error.code(), Some("auth_guards_not_registered"));
    let mut running = super::harness()
        .plugin(AuthPlugin::new())
        .boot()
        .await
        .unwrap();
    let error = run(
        running.app(),
        &["auth", "session", "list"],
        &subject("alice"),
    )
    .await
    .unwrap_err();
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error.code(), Some("auth_store_not_registered"));
    running.shutdown().await.unwrap();
}
