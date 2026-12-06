//! 对象存储上传：`UploadHandler` 把文件写进全集群共享的对象存储，locality 声明为 `Shared`。
//! key 由本机生成，浏览器提供的文件名仅作清洗后的后缀；token 为对象 key 加绑定租户的 MAC，读取、签名与删除只接受本前缀下为当前 viewer 租户签发的 token。

mod config;
pub(crate) mod direct;
mod late_write;
mod procedure;
#[cfg(test)]
mod tests;

pub use config::ObjectStoreUploadConfig;

use crate::object_store::ObjectStoreError;
use bytes::Bytes;
use kxed_core::crypto::AppConfig;
use kxed_core::plugin::{PluginResult, PluginRun, ProcessLocalProbe};
use kxed_core::CallFailure;
use kxed_livecell::{
    LiveError, LiveResult, UploadHandler, UploadLocality, UploadRequest, UploadTokenKey,
    UploadedFile, Viewer,
};
use late_write::{LateWrites, PendingWrite};
use object_store::path::Path;
use object_store::signer::{SignedUrlOptions, Signer};
use object_store::{ObjectStore, ObjectStoreExt, PutMode, PutOptions, PutPayload};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

/// 清洗后文件名的上限：对象 key 总长受存储限制，原名只用于辨认。
const MAX_NAME_CHARS: usize = 100;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
/// `livecell.uploads.direct_max_bytes` 的缺省值 100 MiB。
pub(crate) const DIRECT_MAX_BYTES: u64 = 100 * 1024 * 1024;
/// S3 单次 PUT 的上限 5 GiB，更大的文件要走分片上传，直传不支持。
pub(crate) const DIRECT_MAX_BYTES_LIMIT: u64 = 5 * 1024 * 1024 * 1024;

#[derive(Clone)]
pub struct ObjectStoreUploads {
    store: Arc<dyn ObjectStore>,
    signer: Option<Arc<dyn Signer>>,
    prefix: Path,
    timeout: Duration,
    token_key: UploadTokenKey,
    direct_max_bytes: u64,
    late: LateWrites,
    claims: direct::DirectClaims,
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

/// 预检与 build 共用：只读 `livecell.uploads` 与 `app`，漏配或没有可用密钥时预检也要失败，不等到连接存储。
pub(crate) fn check(probe: &ProcessLocalProbe) -> PluginResult {
    let settings = probe.config::<ObjectStoreUploadConfig>()?;
    settings.signing_key(&*probe.config::<AppConfig>()?)?;
    Ok(())
}

/// `ObjectStoreClient` 由 `ObjectStorePlugin` 在 start 时提供，声明的 capability 依赖保证它先 start。
pub(crate) fn install(ctx: &PluginRun, runtime: &kxed_livecell::LivecellRuntime) -> PluginResult {
    let settings = ctx.config::<ObjectStoreUploadConfig>()?;
    let key = settings.signing_key(&*ctx.config::<AppConfig>()?)?;
    let stores = ctx.require_state::<crate::object_store::ObjectStoreClient>()?;
    let mut uploads = ObjectStoreUploads::new(stores.mirrored_store(), &settings.prefix, key)?
        .with_timeout(settings.timeout);
    uploads.direct_max_bytes = settings.direct_max_bytes;
    uploads.late = LateWrites::tracked(ctx.tasks()?, runtime.config().max_in_flight_uploads);
    if let Some(signer) = stores.signer() {
        uploads = uploads.with_signer(signer.clone());
    }
    runtime.set_upload_handler(uploads.handler());
    let service: Arc<dyn kxed_runtime::procedure::UploadService> = Arc::new(uploads.clone());
    ctx.provide(service)?;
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
    /// 任意 `ObjectStore`；无签名能力的存储调用 `signed_url` 时返回 internal 错误。
    /// `token_key` 负责签发与校验 token，多进程或重启前后须使用同一份 secret 构造；密钥轮换时经 `UploadTokenKey::with_previous` 附带轮换前的密钥。
    pub fn new(
        store: Arc<dyn ObjectStore>,
        prefix: &str,
        token_key: UploadTokenKey,
    ) -> Result<Self, String> {
        Ok(Self {
            store,
            signer: None,
            prefix: prefix_path(prefix)?,
            timeout: DEFAULT_TIMEOUT,
            token_key,
            direct_max_bytes: DIRECT_MAX_BYTES,
            late: LateWrites::default(),
            claims: direct::DirectClaims::default(),
        })
    }

    /// 能签名的存储（S3 客户端本身就是 `Signer`）才支持 `signed_url`。
    pub fn with_signer(mut self, signer: Arc<dyn Signer>) -> Self {
        self.signer = Some(signer);
        self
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

    /// `viewer` 是发起读取的可信身份，token 只对签发时同一 guard 与租户（或无租户时的同一主体）有效。
    pub async fn get(&self, token: &str, viewer: &Viewer) -> LiveResult<Bytes> {
        let path = self.locate(token, viewer)?;
        let stored = self.bounded(self.store.head(&path)).await?;
        if stored.size > self.direct_max_bytes {
            return Err(LiveError::invalid("upload exceeds the maximum size"));
        }
        let result = self.bounded(self.store.get(&path)).await?;
        if result.meta.size > self.direct_max_bytes {
            return Err(LiveError::invalid("upload exceeds the maximum size"));
        }
        self.bounded(result.bytes()).await
    }

    /// 让浏览器直接从存储下载的限时 URL，token 校验同 `get`；URL 签入 `attachment`，直接打开时触发下载，即使内容为 `text/html` 也不在存储域名下渲染，`<img>` 等子资源正常加载。
    pub async fn signed_url(
        &self,
        token: &str,
        viewer: &Viewer,
        expires_in: Duration,
    ) -> LiveResult<String> {
        let path = self.locate(token, viewer)?;
        let Some(signer) = &self.signer else {
            return Err(LiveError::internal("this object store cannot sign URLs"));
        };
        let options = SignedUrlOptions::default()
            .with_query([("response-content-disposition", "attachment")]);
        let url = self
            .bounded(signer.signed_url_opts(axum::http::Method::GET, &path, expires_in, &options))
            .await?;
        Ok(url.to_string())
    }

    async fn put(&self, request: UploadRequest) -> LiveResult<UploadedFile> {
        let path = self.key(&request.page, &request.name);
        let size = request.bytes.len() as u64;
        let content_type = kxed_core::detect_mime(&request.bytes).to_owned();
        let options = PutOptions {
            mode: PutMode::Create,
            ..Default::default()
        };
        let payload = PutPayload::from(request.bytes);
        let (store, key) = (self.store.clone(), path.clone());
        let put = async move { store.put_opts(&key, payload, options).await.map(drop) };
        if let Err(error) = self.write(&path, Box::pin(put)).await {
            if mirror_failed(&error) {
                self.forget(&path).await;
            }
            return Err(error);
        }
        Ok(UploadedFile {
            token: self
                .token_key
                .sign_file(path.as_ref(), size, &content_type, &request.viewer),
            name: request.name,
            content_type,
            size,
        })
    }

    /// FileUpload 的 `verify_token` 用它：字段值是浏览器可写的，只认本实例为该 viewer 签发的 token。
    pub fn accepts(&self, token: &str, viewer: &Viewer) -> bool {
        self.locate(token, viewer).is_ok()
    }

    /// 可直接交给 `FileUpload::verify_token`：要求 token 带实测体积与 MIME 签名封条，拒绝未实测的预签 token。
    pub fn verifier(&self) -> impl Fn(&str, &Viewer) -> bool + Send + Sync + 'static {
        let uploads = self.clone();
        move |token, viewer| {
            UploadTokenKey::metadata(token).is_some() && uploads.accepts(token, viewer)
        }
    }

    async fn discard(&self, file: UploadedFile, viewer: Viewer) -> LiveResult {
        let path = self.locate(&file.token, &viewer)?;
        match self.bounded(self.store.delete(&path)).await {
            Err(error) if error.kind() == kxed_livecell::LiveErrorKind::NotFound => Ok(()),
            outcome => outcome,
        }
    }

    /// 已写出却不会有 token 指向的对象（镜像写失败、回报中途失败）尽力删掉；删不掉只记 warn，原错误照常返回。
    async fn forget(&self, path: &Path) {
        match self.bounded(self.store.delete(path)).await {
            Err(error) if error.kind() != kxed_livecell::LiveErrorKind::NotFound => {
                tracing::warn!(error = %error, "livecell: removing an upload that no token points to failed");
            }
            _ => {}
        }
    }

    /// 写入 `path` 的请求超时后不丢弃：它已发给存储，交给 `late` 等结局后删除，本次照常回 503。
    async fn write(&self, path: &Path, mut write: PendingWrite) -> LiveResult {
        match tokio::time::timeout(self.timeout, &mut write).await {
            Ok(outcome) => outcome.map_err(store_error),
            Err(_) => {
                self.late
                    .adopt(self.store.clone(), path.clone(), write, self.timeout);
                Err(LiveError::unavailable("object store request timed out"))
            }
        }
    }

    fn key(&self, page: &str, name: &str) -> Path {
        let object = format!("{}-{}", kxed_utils::id::next_id(), sanitize(name));
        self.prefix.clone().join(sanitize(page)).join(object)
    }

    /// token 来自浏览器与业务存储：MAC 必须由本 key 为 viewer 租户签发，对象 key 必须通过路径规则解析（拒绝 `.`、`..` 与空段）且落在本前缀下，否则一律按不存在处理。
    fn locate(&self, token: &str, viewer: &Viewer) -> LiveResult<Path> {
        self.token_key
            .open(token, viewer)
            .and_then(|reference| self.contained(reference))
            .ok_or_else(|| LiveError::not_found("upload not found"))
    }

    fn contained(&self, reference: &str) -> Option<Path> {
        let path = Path::parse(reference).ok()?;
        path.prefix_match(&self.prefix)?.next()?;
        Some(path)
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
/// 镜像写失败同样是 Generic，但主存储已写入，是终局的 500，浏览器不重发，code 沿用对象存储的。其余是对这次请求的终局结论。
pub(crate) fn store_error(error: object_store::Error) -> LiveError {
    match error {
        object_store::Error::NotFound { .. } => LiveError::not_found("upload not found"),
        error => match mirror_failure(&error).map(CallFailure::code) {
            Some(code) => LiveError::internal(error).with_code(code),
            None if matches!(error, object_store::Error::Generic { .. }) => {
                LiveError::unavailable(error)
            }
            None => LiveError::internal(error),
        },
    }
}

/// `store_error` 把镜像失败归为 `Internal` 并留下原错误作 source。
pub(crate) fn mirror_failed(error: &LiveError) -> bool {
    std::error::Error::source(error)
        .and_then(|source| source.downcast_ref::<object_store::Error>())
        .and_then(mirror_failure)
        .is_some()
}

fn mirror_failure(error: &object_store::Error) -> Option<&ObjectStoreError> {
    let object_store::Error::Generic { source, .. } = error else {
        return None;
    };
    source
        .downcast_ref::<ObjectStoreError>()
        .filter(|error| matches!(error, ObjectStoreError::Mirror { .. }))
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
