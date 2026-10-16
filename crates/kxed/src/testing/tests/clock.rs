use crate::prelude::*;
use crate::testing::{config, TestApp};
use std::time::Duration;

#[derive(Serialize, Deserialize)]
struct Reminder;

#[task]
impl NormalTask for Reminder {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

const DAY: Duration = Duration::from_secs(86_400);
const LATER: Duration = Duration::from_secs(2 * 3_600);

async fn remind(ctx: AppCtx) -> Result<StatusCode, AppErr> {
    ctx.submit(Reminder).at(ctx.now() + LATER).await?;
    ctx.submit(Reminder).after(LATER).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 冻结并前移一天后，handler 用 `ctx.now()` 算出的 `.at` 与 `.after` 都按应用时间记录，执行时刻正好晚两小时。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn submissions_follow_the_test_clock() {
    let loader = config()
        .with_override("tasks.execution.enabled", false)
        .unwrap();
    let app = App::new().config(loader).routes(|router| {
        router.post("/remind", remind);
    });
    let app = TestApp::start(app).await.unwrap();
    let frozen = app.clock().freeze();
    app.clock().travel(DAY);
    app.post("/remind").await.assert_status(204);
    let run_at: Vec<_> = app
        .submissions::<Reminder>()
        .into_iter()
        .map(|submission| submission.run_at)
        .collect();
    app.shutdown().await.unwrap();
    let expected = Some(frozen + DAY + LATER);
    assert_eq!(run_at, vec![expected, expected]);
}

#[cfg(feature = "auth")]
mod auth {
    use super::*;
    use crate::plugins::auth::{
        AuthError, AuthPlugin, AuthPrincipal, AuthSessionValidator, MemoryAuthStore,
        StoredAuthSession,
    };

    struct Anyone;

    impl AuthSessionValidator for Anyone {
        async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
            Ok(true)
        }
    }

    async fn me(ctx: AppCtx) -> Result<String, AppErr> {
        Ok(ctx.require_identity().await?.subject().to_owned())
    }

    /// `acting_as` 的 token 在时钟前移过有效期之后被认证层拒绝。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_token_expires_when_the_clock_travels_past_its_lifetime() {
        let auth = AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), Anyone);
        let app = App::new().plugin(auth).routes(|router| {
            router.get("/me", me);
        });
        let app = TestApp::start(app).await.unwrap();
        let user = app.acting_as(AuthPrincipal::new("7")).await;
        let fresh = user.get("/me").await;
        app.clock().travel(8 * DAY);
        let expired = user.get("/me").await;
        app.shutdown().await.unwrap();
        fresh.assert_status(200);
        assert_eq!(fresh.text(), "7");
        expired.assert_status(401);
    }
}
