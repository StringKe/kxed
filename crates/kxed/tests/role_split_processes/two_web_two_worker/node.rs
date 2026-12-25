//! 场景 F 子进程节点：承载常规任务、持租约挂起任务、1 秒 Cron 与 Livecell 表单组件。

use crate::support::{ADDR_FILE_ENV, append_event};
use kxed::plugins::livecell::sdui::{SchemaRender, TextInput};
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult, LivecellPlugin, MountCtx,
    RenderCtx, RenderSsr,
};
use kxed::prelude::*;
use kxed::task::{TaskId, TaskService};
use kxed::view::view;
use serde_json::{Value, json};
use std::fs::OpenOptions;
use std::path::PathBuf;
use std::sync::OnceLock;

pub(super) const CHILD_ENTRY: &str = "two_web_two_worker::node::child_entry";
pub(super) const ROLE_ENV: &str = "KXED_TEST_2W2W_ROLE";
pub(super) const DB_ENV: &str = "KXED_TEST_2W2W_DB_URL";
pub(super) const LOG_ENV: &str = "KXED_TEST_2W2W_EVENT_LOG";
pub(super) const PARK_MARKER_ENV: &str = "KXED_TEST_2W2W_PARK_MARKER";
/// 64 字节高熵测试用 `app.key`（标准 base64），两台无 Fabric 的 `web` 进程共享同一密钥。
const SHARED_APP_KEY: &str =
    "ERMzF/oh5X0bfssWaTk9vOlp5tEYlaOpl4hbSjsODL1s9+KMHHl9qlUN5DHxjQMRMDqXOZ3Szvw9rnECyB7u1A==";

static EVENT_LOG: OnceLock<PathBuf> = OnceLock::new();
static PARK_MARKER: OnceLock<PathBuf> = OnceLock::new();

#[derive(Clone, Debug, Serialize, Deserialize)]
struct MultiWebJob {
    label: String,
}

#[task(
    max_input = 128,
    max_result = 128,
    name = "test.role_split.multi_web_job"
)]
impl NormalTask for MultiWebJob {
    async fn run(self, _ctx: &TaskCtx) -> Result<String, String> {
        let pid = std::process::id();
        if let Some(log) = EVENT_LOG.get() {
            append_event(log, &format!("job {} {pid}", self.label));
        }
        Ok(format!("ok:{}:{pid}", self.label))
    }
}

/// 首次认领它的 worker 原子抢占标记文件后挂起持租约直至被 SIGKILL，幸存 worker 租约到期后接管完成。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct LeaseHoldJob {
    label: String,
}

#[task(
    max_input = 128,
    max_result = 128,
    name = "test.role_split.lease_hold_job"
)]
impl NormalTask for LeaseHoldJob {
    async fn run(self, _ctx: &TaskCtx) -> Result<String, String> {
        let pid = std::process::id();
        let marker = PARK_MARKER.get().expect("park marker configured");
        if OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(marker)
            .is_ok()
        {
            if let Some(log) = EVENT_LOG.get() {
                append_event(log, &format!("parked {} {pid}", self.label));
            }
            std::future::pending::<()>().await;
        }
        if let Some(log) = EVENT_LOG.get() {
            append_event(log, &format!("completed {} {pid}", self.label));
        }
        Ok(format!("recovered:{}:{pid}", self.label))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct MultiWebCron;

#[task(
    max_input = 64,
    max_result = 64,
    name = "test.role_split.multi_web_cron"
)]
impl NormalTask for MultiWebCron {
    async fn run(self, ctx: &TaskCtx) -> Result<(), String> {
        let pid = std::process::id();
        if let Some(log) = EVENT_LOG.get() {
            append_event(log, &format!("cron {} {pid}", ctx.id()));
        }
        Ok(())
    }
}

#[derive(Default)]
struct SharedDraftForm {
    subject: String,
}

impl LiveComponent for SharedDraftForm {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "field:subject" => {
                self.subject = event.payload["value"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                Ok(())
            }
            "save" => {
                let subject = ctx
                    .field_store()
                    .get("subject")
                    .and_then(Value::as_str)
                    .unwrap_or(&self.subject);
                ctx.return_value(json!({
                    "subject": subject,
                    "pid": std::process::id(),
                }));
                Ok(())
            }
            _ => Err(LiveError::not_found("unknown event")),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let input = ctx.render(
            TextInput::make("subject")
                .label("Subject")
                .value(&self.subject)
                .live(),
        );
        let id = ctx.component_id();
        view! {
            <section data-livecell-id={id}>
                {input}
            </section>
        }
    }
}

async fn submit_job(ctx: AppCtx, Path(label): Path<String>) -> Result<String, AppErr> {
    let handle = ctx.submit(MultiWebJob { label }).await?;
    Ok(handle.id().to_string())
}

async fn submit_lease_job(ctx: AppCtx, Path(label): Path<String>) -> Result<String, AppErr> {
    let handle = ctx.submit(LeaseHoldJob { label }).await?;
    Ok(handle.id().to_string())
}

async fn job_status(ctx: AppCtx, Path(raw_id): Path<String>) -> Result<String, AppErr> {
    let id: TaskId = raw_id
        .parse()
        .map_err(|_| AppErr::bad_request("invalid task id"))?;
    let service = ctx
        .state::<TaskService>()
        .ok_or_else(|| AppErr::internal("TaskService missing"))?;
    let status = service
        .lookup_task::<MultiWebJob>(id)
        .await?
        .status()
        .await?;
    Ok(status.to_string())
}

async fn lease_job_status(ctx: AppCtx, Path(raw_id): Path<String>) -> Result<String, AppErr> {
    let id: TaskId = raw_id
        .parse()
        .map_err(|_| AppErr::bad_request("invalid task id"))?;
    let service = ctx
        .state::<TaskService>()
        .ok_or_else(|| AppErr::internal("TaskService missing"))?;
    let status = service
        .lookup_task::<LeaseHoldJob>(id)
        .await?
        .status()
        .await?;
    Ok(status.to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "child process entry for role_split_processes two_web_two_worker scenario"]
async fn child_entry() {
    let role = std::env::var(ROLE_ENV).expect("ROLE_ENV");
    let db_url = std::env::var(DB_ENV).expect("DB_ENV");
    let addr_file = std::env::var(ADDR_FILE_ENV).expect("ADDR_FILE_ENV");
    let log_path = PathBuf::from(std::env::var(LOG_ENV).expect("LOG_ENV"));
    let marker = PathBuf::from(std::env::var(PARK_MARKER_ENV).expect("PARK_MARKER_ENV"));
    let _ = EVENT_LOG.set(log_path);
    let _ = PARK_MARKER.set(marker);

    let loader = ConfigLoader::testing()
        .with_override("server.role", role.as_str())
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.addr_file", addr_file.as_str())
        .unwrap()
        .with_override("server.shutdown.drain_delay", "0s")
        .unwrap()
        .with_override("app.key", SHARED_APP_KEY)
        .unwrap()
        .with_override("tasks.storage.url", db_url.as_str())
        .unwrap()
        .with_override("tasks.storage.lease_duration", "1s")
        .unwrap()
        .with_override("tasks.storage.poll_interval", "50ms")
        .unwrap();

    let plugin = LivecellPlugin::new()
        .page("/draft", SharedDraftForm::default)
        .expect("register /draft");

    App::new()
        .without_logging()
        .config(loader)
        .cron(CronSchedule::parse("* * * * * * *").unwrap(), MultiWebCron)
        .plugin(plugin)
        .routes(|router| {
            router
                .post("/submit-job/{label}", submit_job)
                .get("/job-status/{id}", job_status)
                .post("/submit-lease/{label}", submit_lease_job)
                .get("/lease-status/{id}", lease_job_status);
        })
        .run()
        .await
        .expect("child 2w2w node run");
}
