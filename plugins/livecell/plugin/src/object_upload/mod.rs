//! 对象存储上传：`UploadHandler` 把文件写进全集群共享的对象存储，locality 声明为 `Shared`。
//! key 由本机生成，浏览器给的文件名只作清洗后的后缀；读取、签名与删除只接受本前缀下的 key。

mod config;
#[cfg(test)]
mod tests;

pub use config::S3UploadSettings;

use bytes::Bytes;
use kxed_core::ExposeSecret;
use kxed_livecell::{
    LiveError, LiveResult, UploadHandler, UploadLocality, UploadRequest, UploadedFile, Viewer,
};
use object_store::path::Path;
use object_store::signer::Signer;
use object_store::{ObjectStore, ObjectStoreExt, PutMode, PutOptions, PutPayload};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

/// 清洗后文件名的上限：对象 key 总长受存储限制，原名只用于辨认。
const MAX_NAME_CHARS: usize = 100;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct ObjectStoreUploads {
    store: Arc<dyn ObjectStore>,
    signer: Option<Arc<dyn Signer>>,
    prefix: Path,
    timeout: Duration,
}

impl std::fmt::Debug for ObjectStoreUploads {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ObjectStoreUploads")
            .field("store", &self.store.to_string())
            .field("prefix", &self.prefix.as_ref())
            .finish_non_exhaustive()
    }
}

pub(crate) fn install(
    ctx: &mut kxed_core::plugin::PluginBuild,
    runtime: &kxed_livecell::LivecellRuntime,
) -> kxed_core::plugin::PluginResult {
    let settings = ctx.config::<S3UploadSettings>()?;
    let uploads = ObjectStoreUploads::s3(&settings)?;
    runtime.upload_handler(uploads.handler());
    ctx.provide(uploads)?;
    Ok(())
}

pub(crate) fn prefix_path(prefix: &str) -> Result<Path, String> {
    let path = Path::parse(prefix).map_err(|error| error.to_string())?;
    if path.is_root() {
        return Err("object store upload prefix must not be empty".to_string());
    }
    Ok(path)
}

impl ObjectStoreUploads {
    /// 任意 `ObjectStore`。没有签名能力的存储调用 `signed_url` 时返回 internal 错误。
    pub fn new(store: Arc<dyn ObjectStore>, prefix: &str) -> Result<Self, String> {
        Ok(Self {
            store,
            signer: None,
            prefix: prefix_path(prefix)?,
            timeout: DEFAULT_TIMEOUT,
        })
    }

    pub fn s3(settings: &S3UploadSettings) -> Result<Self, String> {
        kxed_core::ConfigSection::validate(settings).map_err(|error| error.to_string())?;
        // with_client_options 整体替换客户端选项，allow_http 也存在其中，必须排在它之后设置。
        let mut builder = object_store::aws::AmazonS3Builder::new()
            .with_client_options(object_store::ClientOptions::new().with_timeout(settings.timeout))
            .with_bucket_name(&settings.bucket)
            .with_region(&settings.region)
            .with_allow_http(settings.allow_http)
            .with_virtual_hosted_style_request(settings.virtual_hosted_style);
        if !settings.endpoint.is_empty() {
            builder = builder.with_endpoint(&settings.endpoint);
        }
        let key_id = settings.access_key_id.expose_secret();
        let secret = settings.secret_access_key.expose_secret();
        if !key_id.is_empty() || !secret.is_empty() {
            builder = builder
                .with_access_key_id(key_id)
                .with_secret_access_key(secret);
        }
        // 构建错误可能带上配置值，只报类别，不回显凭据。
        let s3 = Arc::new(builder.build().map_err(|_| {
            "livecell.uploads.s3 could not build an S3 client: check bucket, region and endpoint"
                .to_string()
        })?);
        Ok(Self {
            store: s3.clone(),
            signer: Some(s3),
            prefix: prefix_path(&settings.prefix)?,
            timeout: settings.timeout,
        })
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// 写入共享存储的 handler；浏览器拿到 200 之前的失败经 `on_discard` 删除已写对象。
    pub fn handler(&self) -> UploadHandler {
        let upload = self.clone();
        let discard = self.clone();
        UploadHandler::new(move |request| {
            let uploads = upload.clone();
            async move { uploads.put(request).await }
        })
        .on_discard(move |file, viewer| {
            let uploads = discard.clone();
            async move { uploads.discard(file, viewer).await }
        })
        .locality(UploadLocality::Shared)
    }

    pub async fn get(&self, token: &str) -> LiveResult<Bytes> {
        let path = self.locate(token)?;
        let result = self.bounded(self.store.get(&path)).await?;
        self.bounded(result.bytes()).await
    }

    /// 让浏览器直接从存储下载的限时 URL。
    pub async fn signed_url(&self, token: &str, expires_in: Duration) -> LiveResult<String> {
        let path = self.locate(token)?;
        let Some(signer) = &self.signer else {
            return Err(LiveError::internal("this object store cannot sign URLs"));
        };
        let url = self
            .bounded(signer.signed_url(axum::http::Method::GET, &path, expires_in))
            .await?;
        Ok(url.to_string())
    }

    async fn put(&self, request: UploadRequest) -> LiveResult<UploadedFile> {
        let path = self.key(&request.page, &request.name);
        let size = request.bytes.len() as u64;
        let options = PutOptions {
            mode: PutMode::Create,
            ..Default::default()
        };
        let payload = PutPayload::from(request.bytes);
        self.bounded(self.store.put_opts(&path, payload, options))
            .await?;
        Ok(UploadedFile {
            token: path.to_string(),
            name: request.name,
            content_type: request.content_type,
            size,
        })
    }

    async fn discard(&self, file: UploadedFile, _viewer: Viewer) -> LiveResult {
        let path = self.locate(&file.token)?;
        match self.bounded(self.store.delete(&path)).await {
            Err(error) if error.kind() == kxed_livecell::LiveErrorKind::NotFound => Ok(()),
            outcome => outcome,
        }
    }

    fn key(&self, page: &str, name: &str) -> Path {
        let object = format!("{}-{}", uuid::Uuid::new_v4(), sanitize(name));
        self.prefix.clone().join(sanitize(page)).join(object)
    }

    /// token 来自浏览器与业务存储：必须能按对象路径规则解析（拒绝 `.`、`..` 与空段），
    /// 且落在本前缀下，否则一律当作不存在。
    fn locate(&self, token: &str) -> LiveResult<Path> {
        let outside = || LiveError::not_found("upload not found");
        let path = Path::parse(token).map_err(|_| outside())?;
        if path
            .prefix_match(&self.prefix)
            .is_none_or(|mut rest| rest.next().is_none())
        {
            return Err(outside());
        }
        Ok(path)
    }

    async fn bounded<T>(
        &self,
        operation: impl Future<Output = object_store::Result<T>>,
    ) -> LiveResult<T> {
        match tokio::time::timeout(self.timeout, operation).await {
            Ok(outcome) => outcome.map_err(store_error),
            Err(_) => Err(LiveError::unavailable("object store request timed out")),
        }
    }
}

/// 超时与 5xx、连接失败（重试后归为 Generic）是存储暂时不可用，浏览器得到 503 与 Retry-After；
/// 其余是对这次请求的终局结论。
pub(crate) fn store_error(error: object_store::Error) -> LiveError {
    match error {
        object_store::Error::NotFound { .. } => LiveError::not_found("upload not found"),
        error @ object_store::Error::Generic { .. } => LiveError::unavailable(error),
        error => LiveError::internal(error),
    }
}

/// 只保留字母数字与 `.`、`_`、`-`，其余替换为 `_`；开头的点去掉，空名回落为 `file`。
pub(crate) fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|character| match character {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '_' | '-' => character,
            _ => '_',
        })
        .take(MAX_NAME_CHARS)
        .collect();
    let trimmed = cleaned.trim_start_matches('.');
    if trimmed.is_empty() {
        "file".to_string()
    } else {
        trimmed.to_string()
    }
}
