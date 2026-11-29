use super::{AsyncExportOutcome, AsyncImportOutcome};
use crate::notify::{AppCtxNotify, Channels, Notification, Recipient};
use crate::spreadsheet::SpreadsheetError;
use kxed_core::AppCtx;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// 异步导入/导出完成后的标准化通知载荷（支持站内信与可选自定义渠道如邮件）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpreadsheetJobNotification {
    pub job_id: String,
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub download_url: Option<String>,
    pub object_key: Option<String>,
    pub custom_channels: Vec<String>,
}

impl SpreadsheetJobNotification {
    pub fn export_ready(outcome: &AsyncExportOutcome, title: impl Into<String>) -> Self {
        Self {
            job_id: outcome.job_id.clone(),
            kind: "export".to_owned(),
            title: title.into(),
            summary: format!("已导出 {} 行", outcome.row_count),
            download_url: outcome.download_url.clone(),
            object_key: Some(outcome.output_key.clone()),
            custom_channels: Vec::new(),
        }
    }

    pub fn import_finished(outcome: &AsyncImportOutcome, title: impl Into<String>) -> Self {
        Self {
            job_id: outcome.job_id.clone(),
            kind: "import".to_owned(),
            title: title.into(),
            summary: format!(
                "成功 {} 行，失败 {} 行",
                outcome.succeeded_rows, outcome.failed_rows
            ),
            download_url: outcome.receipt_download_url.clone(),
            object_key: outcome.receipt_key.clone(),
            custom_channels: Vec::new(),
        }
    }

    pub fn with_channel(mut self, channel: impl Into<String>) -> Self {
        self.custom_channels.push(channel.into());
        self
    }
}

impl Notification for SpreadsheetJobNotification {
    const NAME: &'static str = "spreadsheet_job_completed";

    fn via(&self, _to: &Recipient) -> Channels {
        let mut channels = Channels::new().database();
        for channel in &self.custom_channels {
            channels = channels.custom(channel.as_str());
        }
        channels
    }

    fn to_database(&self) -> Value {
        json!({
            "job_id": self.job_id,
            "kind": self.kind,
            "title": self.title,
            "summary": self.summary,
            "download_url": self.download_url,
            "object_key": self.object_key,
        })
    }
}

/// 经 `NotifyPlugin` 向指定收件人推送异步导入/导出完成通知。
pub async fn notify_job_completed(
    ctx: &AppCtx,
    recipient: Recipient,
    notification: SpreadsheetJobNotification,
) -> Result<(), SpreadsheetError> {
    ctx.notify(recipient, notification)
        .await
        .map(|_| ())
        .map_err(|error| SpreadsheetError::Notification(error.to_string()))
}
