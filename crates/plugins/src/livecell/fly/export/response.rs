use crate::seaorm::sea_orm::DatabaseConnection;
use futures_util::StreamExt;
use kxed_core::http::body::Body;
use kxed_core::http::response::{Html, IntoResponse, Response};
use kxed_core::http::{HeaderValue, StatusCode, header};
use kxed_livecell::fly::resource::transfer::{TransferDownload, TransferFailure};
use kxed_livecell::{LivecellRuntime, Viewer};
use serde_json::json;
use std::sync::Arc;

/// 导出审计记录写进 `SeaOrmPlugin` 的库；`query` 是这次下载的列表查询串。
#[derive(Clone)]
pub(super) struct ExportRecord {
    pub(super) db: DatabaseConnection,
    pub(super) query: Option<String>,
}

impl ExportRecord {
    async fn write(self, resource: &str, viewer: &Viewer) -> Result<(), String> {
        let payload = json!({"resource": resource, "tenant": viewer.tenant(), "query": self.query});
        let written = crate::seaorm::audit::record(&self.db, "fly_export", "export", payload);
        written.await.map_err(|error| {
            let cause = crate::seaorm::ErrorCause::of(&error);
            tracing::error!(target: "kxed::livecell", kind = cause.kind, code = cause.code.as_deref(), "Fly export audit record failed; the download ends with an error");
            "the export could not be recorded".to_owned()
        })
    }
}

/// 响应体在 handler 返回之后才逐页取数，每次取数都要重新进入 procedure 作用域，槽位里的 `list` 才取得到本页身份。
/// 开了审计时最后一块发出之后写一条 `fly_export` 记录，写不进时以错误结尾，浏览器把下载标成失败。
pub(super) fn scoped(
    download: TransferDownload,
    runtime: Arc<LivecellRuntime>,
    viewer: Viewer,
    record: Option<ExportRecord>,
) -> TransferDownload {
    let TransferDownload {
        filename,
        content_type,
        body,
    } = download;
    let resource_stem = filename
        .rsplit_once('.')
        .map_or(filename.as_str(), |(stem, _)| stem)
        .to_owned();
    let record = record.map(|record| (record, resource_stem));
    let body = futures_util::stream::unfold(
        (body, runtime, viewer, record, false),
        |(mut body, runtime, viewer, mut record, failed)| async move {
            if failed {
                return None;
            }
            let item = match runtime.within_procedures(&viewer, body.next()).await {
                Some(item) => item,
                None => {
                    let (record, resource) = record.take()?;
                    let written = record.write(&resource, &viewer);
                    Err(runtime.within_procedures(&viewer, written).await.err()?)
                }
            };
            let failed = item.is_err();
            Some((item, (body, runtime, viewer, record, failed)))
        },
    )
    .boxed();
    TransferDownload {
        filename,
        content_type,
        body,
    }
}

pub(super) fn download_response(download: TransferDownload) -> Response {
    let disposition = format!("attachment; filename=\"{}\"", download.filename);
    let mut response = Response::new(Body::from_stream(download.body));
    let headers = response.headers_mut();
    let content_type = HeaderValue::from_str(&download.content_type)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    headers.insert(header::CONTENT_TYPE, content_type);
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    super::super::http::protected(response)
}

pub(super) fn page(result: Result<String, TransferFailure>) -> Response {
    match result {
        Ok(document) => super::super::http::protected(Html(document).into_response()),
        Err(failure) => failed(failure),
    }
}

pub(super) fn failed(failure: TransferFailure) -> Response {
    let status = StatusCode::from_u16(failure.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = super::super::http::protected(Html(failure.document).into_response());
    *response.status_mut() = status;
    response
}
