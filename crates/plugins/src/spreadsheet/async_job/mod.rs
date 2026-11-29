#[cfg(feature = "notify")]
mod notification;

#[cfg(feature = "notify")]
#[cfg_attr(docsrs, doc(cfg(feature = "notify")))]
pub use notification::{notify_job_completed, SpreadsheetJobNotification};

#[cfg(feature = "object-store")]
use crate::object_store::{ObjectPath, ObjectStoreClient};
#[cfg(feature = "object-store")]
use crate::spreadsheet::{
    run_import, BatchApplyOutcome, CellValue, CursorPage, ExportOptions, ImportOptions,
    ImportedRow, RowMapper, SpreadsheetError, StreamingExport, TabularSchema,
};
use crate::spreadsheet::{ImportMode, SpreadsheetConfig, TabularFormat};
#[cfg(feature = "object-store")]
use bytes::Bytes;
use serde::{Deserialize, Serialize};
#[cfg(feature = "object-store")]
use std::future::Future;
#[cfg(feature = "object-store")]
use std::time::Instant;

/// 导入/导出规模路由结论：小文件同步直出，超大文件转异步后台任务。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferDispatchMode {
    Sync,
    Async,
}

/// 根据文件字节数与可选估计行数判定应走同步直出还是异步后台任务（默认 `<= 2 MiB` 且 `<= 1,000` 行为同步）。
pub fn classify_transfer_size(
    bytes: usize,
    estimated_rows: Option<usize>,
    config: &SpreadsheetConfig,
) -> TransferDispatchMode {
    let over_bytes = bytes > config.max_sync_bytes;
    let over_rows = estimated_rows.is_some_and(|rows| rows > config.max_sync_rows);
    if over_bytes || over_rows {
        TransferDispatchMode::Async
    } else {
        TransferDispatchMode::Sync
    }
}

/// 异步后台导入/导出分块进度快照。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpreadsheetJobProgress {
    pub processed_rows: usize,
    pub succeeded_rows: usize,
    pub failed_rows: usize,
}

/// 异步大文件导入任务输入载荷（可直接序列化提交给 `kxed::task`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsyncImportRequest {
    pub job_id: String,
    pub source_key: String,
    pub filename: String,
    pub format: TabularFormat,
    pub mode: ImportMode,
    pub receipt_prefix: String,
    pub tenant: Option<String>,
    pub actor_id: Option<String>,
}

/// 异步大文件导入任务输出产物。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsyncImportOutcome {
    pub job_id: String,
    pub total_rows: usize,
    pub succeeded_rows: usize,
    pub failed_rows: usize,
    pub rolled_back: bool,
    pub receipt_key: Option<String>,
    pub receipt_download_url: Option<String>,
}

/// 异步大表导出任务输入载荷（可直接序列化提交给 `kxed::task`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsyncExportRequest {
    pub job_id: String,
    pub filename: String,
    pub format: TabularFormat,
    pub output_key: String,
    pub tenant: Option<String>,
    pub actor_id: Option<String>,
}

/// 异步大表导出任务输出产物。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsyncExportOutcome {
    pub job_id: String,
    pub output_key: String,
    pub row_count: u64,
    pub byte_len: usize,
    pub download_url: Option<String>,
    pub elapsed_ms: u64,
}

/// 异步大表导入导出编排器：协同 `object-store` 读写、分块导入导出与限时下载链接签发。
#[cfg(feature = "object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
#[derive(Clone)]
pub struct AsyncSpreadsheetRunner {
    store: ObjectStoreClient,
    config: SpreadsheetConfig,
}

#[cfg(feature = "object-store")]
impl AsyncSpreadsheetRunner {
    pub fn new(store: ObjectStoreClient, config: SpreadsheetConfig) -> Self {
        Self { store, config }
    }

    /// 将大导入源文件上传至 `object-store` 暂存，返回可供异步 `Task` 读取的对象路径。
    pub async fn stage_source_file(
        &self,
        prefix: &str,
        job_id: &str,
        filename: &str,
        bytes: Bytes,
    ) -> Result<ObjectPath, SpreadsheetError> {
        let safe_name: String = filename
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
            .collect();
        let leaf = if safe_name.is_empty() {
            "upload.bin".to_owned()
        } else {
            safe_name
        };
        let clean_prefix = prefix.trim_matches('/');
        let key = if clean_prefix.is_empty() {
            format!("{job_id}/{leaf}")
        } else {
            format!("{clean_prefix}/{job_id}/{leaf}")
        };
        let path = ObjectPath::from(key);
        self.store
            .put(&path, bytes)
            .await
            .map_err(|error| SpreadsheetError::Storage(error.to_string()))?;
        Ok(path)
    }

    /// 执行异步大文件导入：拉取源文件、分块校验落库、生成错误回执落盘并按需签发限时下载链接。
    pub async fn execute_import<T, M, F, Fut, P>(
        &self,
        request: &AsyncImportRequest,
        schema: &TabularSchema,
        options: &ImportOptions,
        mapper: &M,
        mut apply_batch: F,
        mut on_progress: P,
    ) -> Result<AsyncImportOutcome, SpreadsheetError>
    where
        M: RowMapper<T>,
        F: FnMut(Vec<ImportedRow<T>>) -> Fut,
        Fut: Future<Output = Result<BatchApplyOutcome, SpreadsheetError>>,
        P: FnMut(SpreadsheetJobProgress),
    {
        let source_path = ObjectPath::from(request.source_key.as_str());
        let bytes = self
            .store
            .get(&source_path)
            .await
            .map_err(|error| SpreadsheetError::Storage(error.to_string()))?;
        let mut progress = SpreadsheetJobProgress::default();
        let report = run_import(
            Some(&request.filename),
            &bytes,
            schema,
            options,
            mapper,
            |chunk| {
                let chunk_len = chunk.len();
                let fut = apply_batch(chunk);
                progress.processed_rows += chunk_len;
                fut
            },
        )
        .await?;
        progress.processed_rows = report.total_rows;
        progress.succeeded_rows = report.succeeded_rows;
        progress.failed_rows = report.failed_rows;
        on_progress(progress);
        let (receipt_key, receipt_download_url) = if !report.errors.is_empty() {
            let receipt_bytes = report.render_error_receipt(request.format)?;
            let clean_prefix = request.receipt_prefix.trim_matches('/');
            let key = format!(
                "{}/{}-errors.{}",
                clean_prefix,
                request.job_id,
                request.format.extension()
            );
            let key = key.trim_start_matches('/').to_owned();
            let path = ObjectPath::from(key.as_str());
            self.store
                .put(&path, Bytes::from(receipt_bytes))
                .await
                .map_err(|error| SpreadsheetError::Storage(error.to_string()))?;
            let url = self.sign_get_url(&path).await;
            (Some(key), url)
        } else {
            (None, None)
        };
        Ok(AsyncImportOutcome {
            job_id: request.job_id.clone(),
            total_rows: report.total_rows,
            succeeded_rows: report.succeeded_rows,
            failed_rows: report.failed_rows,
            rolled_back: report.rolled_back,
            receipt_key,
            receipt_download_url,
        })
    }

    /// 执行异步大表导出：游标分页生成产物、写入 `object-store` 并按需签发限时下载链接。
    pub async fn execute_export<T, Fetch, FetchFut, Map>(
        &self,
        request: &AsyncExportRequest,
        options: ExportOptions,
        schema: TabularSchema,
        initial_cursor: Option<String>,
        fetch_page: Fetch,
        map_row: Map,
    ) -> Result<AsyncExportOutcome, SpreadsheetError>
    where
        Fetch: FnMut(Option<String>, usize) -> FetchFut,
        FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
        Map: Fn(&T) -> Vec<CellValue>,
    {
        let started = Instant::now();
        let (bytes, row_count) =
            StreamingExport::to_bytes(options, schema, initial_cursor, fetch_page, map_row).await?;
        let byte_len = bytes.len();
        let output_path = ObjectPath::from(request.output_key.as_str());
        self.store
            .put(&output_path, Bytes::from(bytes))
            .await
            .map_err(|error| SpreadsheetError::Storage(error.to_string()))?;
        let download_url = self.sign_get_url(&output_path).await;
        Ok(AsyncExportOutcome {
            job_id: request.job_id.clone(),
            output_key: request.output_key.clone(),
            row_count,
            byte_len,
            download_url,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }

    async fn sign_get_url(&self, path: &ObjectPath) -> Option<String> {
        self.store.signer()?;
        self.store
            .signed_url(
                crate::object_store::object_store::signer::Method::GET,
                path,
                self.config.download_url_lifetime,
            )
            .await
            .ok()
            .map(|url| url.to_string())
    }
}
