//! `task` 与 `resident` 位置的 procedure 跑在多个进程上：Task 存储与集群在进程间共享，执行进程崩溃后由别的进程接管。
//! 认证走标准 `AuthPlugin`（HS256 JWT + `GuardAccess`），procedure 直接挂出 REST 路由与 `/_rpc`，不写裸路由外壳。

use kxed::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest,
};
use kxed::config::SecretString;
use kxed::plugins::auth::install_crypto_provider;
use kxed::plugins::auth::jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use kxed::plugins::auth::{AuthConfig, AuthPlugin};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::task::{task_status, TaskRefInput, TaskView};
use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ISSUER: &str = "procedure-cluster";
const AUDIENCE: &str = "procedure-cluster";

#[kxed::main]
async fn main() -> kxed::Result<()> {
    app(ConfigLoader::new())?.run().await
}

fn app(mut loader: ConfigLoader) -> kxed::Result<App> {
    let overrides: [(&str, Value); 5] = [
        ("audit.actor_id_type", json!("varchar")),
        ("auth.default_policy", json!("required")),
        ("auth.jwt.enabled", json!(true)),
        ("auth.jwt.issuers", json!([ISSUER])),
        ("auth.jwt.audiences", json!([AUDIENCE])),
    ];
    for (path, value) in overrides {
        loader = loader.with_override(path, value)?;
    }
    Ok(App::new()
        .config(loader)
        .plugin(AuthPlugin::new().with_authorizer(Arc::new(Everyone))))
}

struct Everyone;

impl Authorizer for Everyone {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        let allowed = request.action == "jobs.run";
        Box::pin(async move {
            Ok(if allowed {
                AuthzDecision::allow(vec!["everyone".into()], 0)
            } else {
                AuthzDecision::deny(Vec::new(), DenyReason::NoMatchingPermit, 0)
            })
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::DenyAll) })
    }
}

/// 用 `auth.jwt.secret` 签发本机演示用的 10 分钟 Bearer JWT。
#[derive(Command)]
#[command(name = "token issue", offline)]
struct IssueToken {
    subject: String,
}

impl Command for IssueToken {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let auth = ctx.config::<AuthConfig>()?;
        let secret: &SecretString = auth
            .jwt
            .secret
            .as_ref()
            .ok_or_else(|| AppErr::internal("auth.jwt.secret is not set"))?;
        install_crypto_provider();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(AppErr::internal)?;
        let claims = json!({
            "iss": ISSUER,
            "aud": AUDIENCE,
            "sub": self.subject,
            "exp": now.as_secs() + 600,
        });
        let key = EncodingKey::from_base64_secret(secret.expose_secret())
            .map_err(|error| AppErr::internal(error.to_string()))?;
        let token = encode(&Header::new(Algorithm::HS256), &claims, &key)
            .map_err(|error| AppErr::internal(error.to_string()))?;
        Ok(Output::text(token))
    }
}

#[derive(Serialize, Deserialize, Validate, ToSchema)]
struct Job {
    #[garde(length(min = 1, max = 64))]
    name: String,
}

/// 开始时与完成时各在 `JOBS_LOG` 记一行本进程 pid；等 `JOBS_RELEASE` 文件出现才完成，测试借这个窗口杀掉执行进程。
#[mutation(name = "jobs.run", post = "/jobs", permission = "jobs.run", task)]
async fn run_job(_ctx: &AppCtx, input: Job) -> Result<u32, AppErr> {
    let pid = std::process::id();
    record(&format!("start {} {pid}", input.name))?;
    let release = std::env::var("JOBS_RELEASE").map_err(AppErr::internal)?;
    while !std::path::Path::new(&release).exists() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    record(&format!("done {} {pid}", input.name))?;
    Ok(pid)
}

/// 查询当前登录者自己提交的作业进度；别人的作业返回 404。
#[query(name = "jobs.status", get = "/jobs/status")]
async fn job_status(ctx: &AppCtx, input: TaskRefInput) -> Result<TaskView, AppErr> {
    ctx.call(task_status, input).await
}

fn record(line: &str) -> Result<(), AppErr> {
    let path = std::env::var("JOBS_LOG").map_err(AppErr::internal)?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{line}")?;
    Ok(())
}

#[derive(Default)]
struct Room {
    hits: u64,
}

#[resident(name = "example.room")]
impl Resident for Room {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Self::default())
    }
}

#[derive(Serialize, Deserialize, Validate, ToSchema)]
struct Hit {
    #[garde(length(min = 1, max = 64))]
    room: String,
}

#[mutation(
    name = "rooms.hit",
    post = "/rooms/{room}/hit",
    permission = "jobs.run",
    resident(Room, key = "room")
)]
async fn hit(_ctx: &AppCtx, room: &mut Room, _input: Hit) -> Result<u64, AppErr> {
    room.hits += 1;
    Ok(room.hits)
}
