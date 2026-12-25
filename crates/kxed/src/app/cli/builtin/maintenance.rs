//! `down` 与 `up`：写共享 Task 存储或业务库里的维护状态行，共用它的服务进程在一个 `tasks.storage.poll_interval`（缺省 100ms，业务库是 1s）内跟上；
//! 两者都没有时写工作目录下的 `kxed-maintenance` 文件，只有本机同一工作目录的进程读得到，所以部署配置按多进程写时拒绝执行。

use crate::app::command::ClusteredDeployment;
use crate::protocol::http::maintenance::{BYPASS_PREFIX, DEFAULT_RETRY_SECS};
use kxed_core::command::{Cell, Command, Output, Record, prompt_secret, usage_error};
use kxed_core::{AppCtx, AppErr, ExposeSecret, StatusCode};
use kxed_runtime::task::{
    Maintenance, MaintenanceError, TaskPlugin, TaskService, maintenance_service,
};
use std::path::PathBuf;
use std::sync::Arc;

const CLUSTERED_LOCAL_FILE: &str = "the configuration runs several processes (fabric.seeds, or fabric.placement.expected_nodes or quorum above 1), but neither Task storage nor a business database is configured, so maintenance would only be written to the kxed-maintenance file in this working directory, which the other processes never read; the command is refused. Set database.url to the shared PostgreSQL, MySQL or TiDB business database, or tasks.storage.url to a shared Task storage server including Redis or Valkey, on every process, then run the command again";

#[derive(Command)]
#[command(
    name = "down",
    owners = [TaskPlugin],
    destructive,
    about = "Put the app into maintenance: business HTTP routes and WebSocket upgrades answer 503",
    long_about = "Every process that shares the Task storage or the business database follows; without either, only processes on this machine in the same working directory follow, and a multi-process configuration is refused. Processes pick the change up within one tasks.storage.poll_interval (100ms by default), or within 1s when the state lives in the business database. /healthz, /readyz, /metrics and the management port keep answering, /readyz stays 200, established WebSocket connections stay open, and Tasks and Cron keep running. --secret generates a random bypass secret and prints the bypass path once; --secret-stdin reads your own secret instead, prompted without echo on a terminal, otherwise the first line of stdin (with --force), so it never appears in argv or the shell history. Opening the bypass path in a browser sets a cookie that lets that browser through. Wrong secrets are counted per source (the client address SecurityPlugin restores, an IPv4 address or IPv6 /64) in each process: ten within a minute make the path answer 429 to that source until the minute ends, while other sources keep trying; once a process has counted 1000 sources in that minute, sources not yet counted also get 429 until it ends. Running down again replaces the previous settings; `up` ends maintenance. The scope field says where the state was written: shared (the Task storage, or the business database when no Task storage is open) or local (the file named in the file field)."
)]
pub(crate) struct Down {
    #[arg(
        long,
        value_name = "SECS",
        range = 1..,
        help = "Retry-After seconds in the 503 response; 60 when omitted"
    )]
    retry: Option<u32>,
    #[arg(
        conflicts_with = "secret_stdin",
        help = "Generate a random bypass secret; the bypass path is printed once"
    )]
    secret: bool,
    #[arg(
        conflicts_with = "secret",
        help = "Read the bypass secret, prompted on a terminal, otherwise the first line of stdin; 32 to 128 characters of A-Z, a-z, 0-9, - and _"
    )]
    secret_stdin: bool,
    #[arg(long, value_name = "TEXT", help = "Message in the 503 response")]
    message: Option<String>,
    #[arg(help = "Preview maintenance settings and target scope without writing state")]
    dry_run: bool,
}

impl Down {
    fn maintenance(&self) -> Maintenance {
        let mut maintenance = Maintenance::new();
        if let Some(retry) = self.retry {
            maintenance = maintenance.with_retry_after(retry);
        }
        if let Some(message) = &self.message {
            maintenance = maintenance.with_message(message.clone());
        }
        maintenance
    }

    /// 口令只来自生成或终端与 stdin，不经 argv：argv 会留在 ps、shell history 与 `kubectl exec` 的审计日志里。
    async fn secret(&self) -> Result<Option<String>, AppErr> {
        if self.secret {
            return Ok(Some(Maintenance::generate_bypass_secret()));
        }
        if !self.secret_stdin {
            return Ok(None);
        }
        let read = prompt_secret("maintenance bypass secret", "Bypass secret: ").await?;
        Ok(Some(read.expose_secret().to_owned()))
    }
}

impl Command for Down {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        target(ctx).map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let (service, file) = target(ctx)?;
        if self.dry_run {
            let bypass = if self.secret {
                Some("<generated>".to_owned())
            } else if self.secret_stdin {
                Some("<stdin>".to_owned())
            } else {
                None
            };
            let record = Record::new()
                .field("dry_run", true)
                .field("action", "would_enable_maintenance")
                .field("maintenance", true)
                .field("retry_after_secs", self.retry.unwrap_or(DEFAULT_RETRY_SECS))
                .field("message", Cell::opt(self.message))
                .field("bypass", Cell::opt(bypass));
            return Ok(
                scoped_dry_run(record, file, "dry-run: maintenance state was not written").into(),
            );
        }
        let secret = self.secret().await?;
        let maintenance = match &secret {
            Some(secret) => self
                .maintenance()
                .with_bypass_secret(secret)
                .map_err(|error| usage_error(format!("--secret-stdin: {error}")))?,
            None => self.maintenance(),
        };
        service
            .set_maintenance(Some(maintenance))
            .await
            .map_err(refused)?;
        let generated = secret.filter(|_| self.secret);
        Ok(scoped(shown(self.retry, generated, self.message), file).into())
    }
}

#[derive(Command)]
#[command(
    name = "up",
    owners = [TaskPlugin],
    about = "End the maintenance started by down; an app that is not in maintenance stays as it is",
    long_about = "Every process that shares the Task storage or the business database follows; without either, only processes on this machine in the same working directory follow, and a multi-process configuration is refused."
)]
pub(crate) struct Up {
    #[arg(help = "Preview the maintenance scope that would be cleared without writing state")]
    dry_run: bool,
}

impl Command for Up {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        target(ctx).map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let (service, file) = target(ctx)?;
        if self.dry_run {
            let record = Record::new()
                .field("dry_run", true)
                .field("action", "would_disable_maintenance")
                .field("maintenance", false);
            return Ok(
                scoped_dry_run(record, file, "dry-run: maintenance state was not cleared").into(),
            );
        }
        service.set_maintenance(None).await.map_err(refused)?;
        Ok(scoped(Record::new().field("maintenance", false), file).into())
    }
}

/// 维护状态写到哪里：`None` 是共享控制行，`Some` 是只有本机同一工作目录的进程读得到的文件（绝对路径）。
fn target(ctx: &AppCtx) -> Result<(Arc<TaskService>, Option<PathBuf>), AppErr> {
    let service = maintenance_service(ctx)?;
    let Some(file) = service.local_maintenance_file() else {
        return Ok((service, None));
    };
    if ctx.state::<ClusteredDeployment>().is_some() {
        return Err(
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, CLUSTERED_LOCAL_FILE)
                .with_code("task_shared_storage_required"),
        );
    }
    let file = std::path::absolute(&file).unwrap_or(file);
    Ok((service, Some(file)))
}

fn scoped(record: Record, file: Option<PathBuf>) -> Record {
    match file {
        None => record
            .field("scope", "shared")
            .field("file", Cell::opt(None::<String>)),
        Some(file) => {
            let file = file.display().to_string();
            let note = format!(
                "maintenance is written to {file} and applies only to serving processes on this machine that run in the same working directory"
            );
            record
                .field("scope", "local")
                .field("file", file)
                .note(note)
        }
    }
}

fn scoped_dry_run(record: Record, file: Option<PathBuf>, note: &'static str) -> Record {
    match file {
        None => record
            .field("scope", "shared")
            .field("file", Cell::opt(None::<String>))
            .note(note),
        Some(file) => record
            .field("scope", "local")
            .field("file", file.display().to_string())
            .note(note),
    }
}

/// 文案与 secret 放不进控制行是用法错误（退出 64），其余沿用控制面的错误映射。
fn refused(error: MaintenanceError) -> AppErr {
    match error {
        MaintenanceError::MessageTooLarge | MaintenanceError::InvalidBypassSecret => {
            usage_error(error.to_string())
        }
        error => error.into(),
    }
}

/// 放行路径只在执行 `down` 的终端上出现一次，存储里没有可以读回它的地方；`--secret-stdin` 的口令是操作者自己给的，输出不回写它。
fn shown(retry: Option<u32>, secret: Option<String>, message: Option<String>) -> Record {
    let bypass = secret.map(|secret| format!("{BYPASS_PREFIX}{secret}"));
    Record::new()
        .field("maintenance", true)
        .field("retry_after_secs", retry.unwrap_or(DEFAULT_RETRY_SECS))
        .field("message", Cell::opt(message))
        .field("bypass", Cell::opt(bypass))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::command::USAGE_CODE;

    #[test]
    fn an_oversized_message_is_a_usage_error_and_other_failures_keep_their_mapping() {
        let too_large = refused(MaintenanceError::MessageTooLarge);
        assert_eq!(too_large.code(), Some(USAGE_CODE));
        let timeout = refused(MaintenanceError::Timeout);
        assert_eq!(timeout, AppErr::from(MaintenanceError::Timeout));
    }

    fn text(record: &Record, key: &str) -> String {
        let (_, cell) = record
            .fields()
            .iter()
            .find(|(name, _)| *name == key)
            .unwrap();
        cell.text()
    }

    #[test]
    fn the_result_names_the_bypass_path_and_the_effective_retry() {
        let record = shown(None, Some("s3cret-s3cret-s3cret".to_owned()), None);
        assert_eq!(text(&record, "maintenance"), "true");
        assert_eq!(
            text(&record, "retry_after_secs"),
            DEFAULT_RETRY_SECS.to_string()
        );
        assert_eq!(
            text(&record, "bypass"),
            "/_kxed/maintenance/s3cret-s3cret-s3cret"
        );
        assert_eq!(text(&record, "message"), "-");
    }

    #[test]
    fn a_local_file_result_says_it_only_reaches_this_machine() {
        let shared = scoped(Record::new(), None);
        assert_eq!(text(&shared, "scope"), "shared");
        assert!(shared.notes().is_empty());
        let local = scoped(
            Record::new(),
            Some(PathBuf::from("/srv/app/kxed-maintenance")),
        );
        assert_eq!(text(&local, "scope"), "local");
        assert_eq!(text(&local, "file"), "/srv/app/kxed-maintenance");
        assert!(local.notes()[0].contains("only to serving processes on this machine"));
    }

    #[tokio::test]
    async fn down_and_up_dry_run_preview_without_mutating_state() {
        use kxed_core::ConfigLoader;
        use kxed_core::plugin::PluginManager;
        use kxed_runtime::task::TaskSettings;

        let repository = ConfigLoader::testing().load().unwrap();
        let mut manager = PluginManager::new();
        manager.provide_framework_state(repository).unwrap();
        manager
            .register(TaskPlugin::new(TaskSettings::default()).with_local_maintenance())
            .unwrap();
        manager.boot().await.unwrap();
        let ctx = AppCtx::new(manager.app_state());
        let service = maintenance_service(&ctx).unwrap();
        let file = service
            .local_maintenance_file()
            .expect("local maintenance file is configured");
        let abs_file = std::path::absolute(&file).unwrap_or_else(|_| file.clone());
        let _ = service.set_maintenance(None).await;

        let down = Down {
            retry: Some(45),
            secret: true,
            secret_stdin: false,
            message: Some("scheduled upgrade".to_owned()),
            dry_run: true,
        };
        let Output::Record(record) = down.run(&ctx).await.unwrap() else {
            panic!("expected record output");
        };
        assert_eq!(text(&record, "dry_run"), "true");
        assert_eq!(text(&record, "action"), "would_enable_maintenance");
        assert_eq!(text(&record, "retry_after_secs"), "45");
        assert_eq!(text(&record, "message"), "scheduled upgrade");
        assert_eq!(text(&record, "bypass"), "<generated>");
        assert_eq!(text(&record, "scope"), "local");
        assert_eq!(text(&record, "file"), abs_file.display().to_string());
        assert_eq!(
            record.notes(),
            &["dry-run: maintenance state was not written"]
        );
        assert!(!file.exists());
        assert_eq!(service.maintenance().await.unwrap(), None);

        // 先真实开启维护模式，再验证 up --dry-run 不清除文件与状态
        let active = Maintenance::new().with_message("live maintenance");
        service.set_maintenance(Some(active.clone())).await.unwrap();
        assert!(file.is_file());

        let up = Up { dry_run: true };
        let Output::Record(record) = up.run(&ctx).await.unwrap() else {
            panic!("expected record output");
        };
        assert_eq!(text(&record, "dry_run"), "true");
        assert_eq!(text(&record, "action"), "would_disable_maintenance");
        assert_eq!(text(&record, "maintenance"), "false");
        assert_eq!(text(&record, "scope"), "local");
        assert_eq!(
            record.notes(),
            &["dry-run: maintenance state was not cleared"]
        );
        assert!(file.is_file());
        assert_eq!(service.maintenance().await.unwrap(), Some(active));

        // 清理测试创建的本地维护文件
        service.set_maintenance(None).await.unwrap();
        assert!(!file.exists());

        // 共享作用域的 dry-run 摘要检查
        let shared = scoped_dry_run(
            Record::new().field("dry_run", true),
            None,
            "dry-run: maintenance state was not written",
        );
        assert_eq!(text(&shared, "scope"), "shared");
        assert_eq!(text(&shared, "file"), "-");
        manager.shutdown().await.unwrap();
    }
}
