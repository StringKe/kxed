//! `down` 与 `up`：写共享 Task 存储里的维护状态行，没有打开 Task 存储时写工作目录下的 `kxed-maintenance` 文件；
//! 共用存储或同一工作目录的服务进程在一个 `tasks.storage.poll_interval`（缺省 100ms）内跟上，命令只需执行一次。

use crate::protocol::http::maintenance::{BYPASS_PREFIX, DEFAULT_RETRY_SECS};
use kxed_core::command::{usage_error, Cell, Command, Output, Record};
use kxed_core::{AppCtx, AppErr};
use kxed_task::{maintenance_service, Maintenance, MaintenanceError, TaskPlugin};

#[derive(Command)]
#[command(
    name = "down",
    plugin = TaskPlugin,
    destructive,
    about = "Put the app into maintenance: business HTTP routes and WebSocket upgrades answer 503 in every process that shares the Task storage, or the working directory when no Task storage is open",
    long_about = "Processes pick the change up within one tasks.storage.poll_interval (100ms by default). /healthz, /readyz, /metrics and the management port keep answering, /readyz stays 200, established WebSocket connections stay open, and Tasks and Cron keep running. With --secret, opening /_kxed/maintenance/<secret> in a browser sets a cookie that lets that browser through. Running down again replaces the previous settings; `up` ends maintenance."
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
        long,
        value_name = "SECRET",
        help = "Let browsers that open /_kxed/maintenance/<SECRET> through; 16 to 128 characters of A-Z, a-z, 0-9, - and _"
    )]
    secret: Option<String>,
    #[arg(long, value_name = "TEXT", help = "Message in the 503 response")]
    message: Option<String>,
}

impl Down {
    fn maintenance(&self) -> Result<Maintenance, AppErr> {
        let mut maintenance = Maintenance::new();
        if let Some(retry) = self.retry {
            maintenance = maintenance.with_retry_after(retry);
        }
        if let Some(message) = &self.message {
            maintenance = maintenance.with_message(message.clone());
        }
        match &self.secret {
            Some(secret) => maintenance
                .with_bypass_secret(secret)
                .map_err(|error| usage_error(format!("--secret: {error}"))),
            None => Ok(maintenance),
        }
    }
}

impl Command for Down {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        self.maintenance()?;
        maintenance_service(ctx).map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        maintenance_service(ctx)?
            .set_maintenance(Some(self.maintenance()?))
            .await
            .map_err(refused)?;
        Ok(shown(self.retry, self.secret, self.message).into())
    }
}

#[derive(Command)]
#[command(
    name = "up",
    plugin = TaskPlugin,
    about = "End maintenance in every process that shares the Task storage, or the working directory when no Task storage is open; an app that is not in maintenance stays as it is"
)]
pub(crate) struct Up {}

impl Command for Up {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        maintenance_service(ctx)?
            .set_maintenance(None)
            .await
            .map_err(refused)?;
        Ok(Record::new().field("maintenance", false).into())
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

/// 放行路径只在执行 `down` 的终端上出现一次，存储里没有可以读回它的地方。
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

    #[test]
    fn the_result_names_the_bypass_path_and_the_effective_retry() {
        let record = shown(None, Some("s3cret-s3cret-s3cret".to_owned()), None);
        let text = |key: &str| {
            let (_, cell) = record
                .fields()
                .iter()
                .find(|(name, _)| *name == key)
                .unwrap();
            cell.text()
        };
        assert_eq!(text("maintenance"), "true");
        assert_eq!(text("retry_after_secs"), DEFAULT_RETRY_SECS.to_string());
        assert_eq!(text("bypass"), "/_kxed/maintenance/s3cret-s3cret-s3cret");
        assert_eq!(text("message"), "-");
    }
}
