use crate::{
    AuthAudit, AuthError, AuthPlugin, AuthPrincipal, AuthSessions, AuthStore, LoginOptions,
    LoginPolicy, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed_core::command::{command_decls, Output, ParsedArgs};
use kxed_core::{AppCtx, AppErr, StatusCode};
use serde_json::json;

/// 记录仍在内存里，但按共享存储报告作用域：等价于命令进程与服务进程连着同一个库。
struct Shared(MemoryAuthStore);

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
        self.0.prune(now, limit).await
    }
}

/// 与分发器同一次序：`check` 通过后才执行命令体。
async fn run(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Result<Output, AppErr> {
    let decl = command_decls()
        .into_iter()
        .find(|decl| decl.path == path)
        .unwrap_or_else(|| panic!("{path:?} is declared"));
    let parsed = (decl.parse)(args).unwrap();
    (decl.check)(&*parsed, ctx).await?;
    (decl.run)(parsed, ctx.clone()).await
}

/// 只执行 `check`：分发器在确认提示之前看到的结局。
async fn check(ctx: &AppCtx, path: &[&str], args: &ParsedArgs) -> Result<(), AppErr> {
    let decl = command_decls()
        .into_iter()
        .find(|decl| decl.path == path)
        .unwrap_or_else(|| panic!("{path:?} is declared"));
    let parsed = (decl.parse)(args).unwrap();
    (decl.check)(&*parsed, ctx).await
}

fn subject(name: &str) -> ParsedArgs {
    let mut args = ParsedArgs::new();
    args.push("subject", name);
    args
}

#[tokio::test]
async fn sessions_and_revoke_act_on_one_subject_in_a_shared_store() {
    let store = Shared(MemoryAuthStore::new(16).unwrap());
    let mut running = super::harness()
        .plugin(AuthPlugin::new().with_store(store, super::accepting()))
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
    let listed = run(&ctx, &["auth", "sessions"], &subject("alice"))
        .await
        .unwrap();
    assert_eq!(listed.to_json().as_array().unwrap().len(), 2);

    let mut phone = subject("alice");
    phone.push("device", "phone");
    let revoked = run(&ctx, &["auth", "revoke"], &phone).await.unwrap();
    assert_eq!(revoked.to_json(), json!({ "revoked": 1 }));
    let left = run(&ctx, &["auth", "sessions"], &subject("alice"))
        .await
        .unwrap()
        .to_json();
    assert_eq!(left.as_array().unwrap().len(), 1);
    assert_eq!(left[0]["device"], json!("laptop"));
    assert!(left[0]["expires_at_ms"].is_u64());
    let bob = run(&ctx, &["auth", "sessions"], &subject("bob"))
        .await
        .unwrap();
    assert_eq!(bob.to_json().as_array().unwrap().len(), 1);

    // 写错的 guard 在 `check` 里就结束：确认提示之前，一条记录都没有撤销。
    let mut mistyped = subject("bob");
    mistyped.push("guard", "amdin");
    let error = check(&ctx, &["auth", "revoke"], &mistyped)
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        error.to_string().contains("amdin is not declared"),
        "{error}"
    );
    let bob = run(&ctx, &["auth", "sessions"], &subject("bob"))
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
    let mut args = ParsedArgs::new();
    args.push("limit", "1000");
    let error = run(running.app(), &["auth", "prune"], &args)
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(error.to_string().contains("process memory"), "{error}");
    running.shutdown().await.unwrap();
}
