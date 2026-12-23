use crate::{LiveResult, Viewer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

type UploadFuture = Pin<Box<dyn Future<Output = LiveResult<UploadedFile>> + Send>>;
type UploadDiscardFuture = Pin<Box<dyn Future<Output = LiveResult> + Send>>;
type UploadFn = Arc<dyn Fn(UploadRequest, UploadCtx) -> UploadFuture + Send + Sync>;
type ImportFn = Arc<dyn Fn(ImportRequest) -> UploadFuture + Send + Sync>;

tokio::task_local! {
    static CURRENT_UPLOAD_CTX: UploadCtx;
}

/// 服务端可信上传上下文：由来源页面路径、Fly 资源标识、记录 ID 与控件声明的元数据组成，绝不取自浏览器可控输入。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadCtx {
    pub path: String,
    pub resource: Option<String>,
    pub record_id: Option<String>,
    pub metadata: BTreeMap<String, String>,
}

/// 在 `UploadHandler` 执行期间读取当前请求的服务端可信 [`UploadCtx`]。
pub fn current_upload_ctx() -> Option<UploadCtx> {
    CURRENT_UPLOAD_CTX.try_with(Clone::clone).ok()
}

#[derive(Clone, Debug)]
pub struct UploadRequest {
    pub page: String,
    pub field: String,
    pub name: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
    pub viewer: Viewer,
}

/// 请应用把一张外部图片下载并存下来。kxed 只转交地址：协议、主机、体积与内容类型都由应用在下载时判定。
#[derive(Clone, Debug)]
pub struct ImportRequest {
    pub page: String,
    pub field: String,
    pub url: String,
    pub viewer: Viewer,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct UploadedFile {
    pub token: String,
    pub name: String,
    pub content_type: String,
    pub size: u64,
}

type DiscardFn = Arc<dyn Fn(UploadedFile, Viewer) -> UploadDiscardFuture + Send + Sync>;

/// handler 写入的存储对集群中其他进程是否可读。多进程部署里上传与后续读取可能落在不同进程，宿主据此在集群中拒绝 `ProcessLocal`、对 `Unspecified` 告警。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UploadLocality {
    #[default]
    Unspecified,
    ProcessLocal,
    Shared,
}

#[derive(Clone)]
pub struct UploadHandler {
    upload: UploadFn,
    import: Option<ImportFn>,
    discard: Option<DiscardFn>,
    locality: UploadLocality,
}

impl UploadHandler {
    /// handler 返回 `LiveError::unavailable` 表示存储暂时不可用：浏览器得到带 `Retry-After` 的 503，不计入 handler 失败；其余类别是对这次上传的终局结论，按 kind 映射状态码。
    pub fn new<F, Fut>(handler: F) -> Self
    where
        F: Fn(UploadRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = LiveResult<UploadedFile>> + Send + 'static,
    {
        Self {
            upload: Arc::new(move |request, _context| Box::pin(handler(request))),
            import: None,
            discard: None,
            locality: UploadLocality::Unspecified,
        }
    }

    /// 接收 [`UploadRequest`] 与服务端可信 [`UploadCtx`] 的上传处理器构造入口（含来源路径、Fly 资源名、记录 ID 与控件元数据）。
    pub fn new_with_ctx<F, Fut>(handler: F) -> Self
    where
        F: Fn(UploadRequest, UploadCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = LiveResult<UploadedFile>> + Send + 'static,
    {
        Self {
            upload: Arc::new(move |request, context| Box::pin(handler(request, context))),
            import: None,
            discard: None,
            locality: UploadLocality::Unspecified,
        }
    }

    /// 按地址转存外部图片，`RichText::import_images` 需要它。执行期间同样可读 [`current_upload_ctx`]，返回值与错误的处理和上传相同。
    pub fn on_import<F, Fut>(mut self, import: F) -> Self
    where
        F: Fn(ImportRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = LiveResult<UploadedFile>> + Send + 'static,
    {
        self.import = Some(Arc::new(move |request| Box::pin(import(request))));
        self
    }

    pub fn locality(mut self, locality: UploadLocality) -> Self {
        self.locality = locality;
        self
    }

    pub fn declared_locality(&self) -> UploadLocality {
        self.locality
    }

    /// 字节写完之后、浏览器拿到 200 之前的任一失败都让这份文件失去唯一引用方，runtime 据此回调删除；不注册时孤儿文件由应用自己的存储回收策略兜底。
    pub fn on_discard<F, Fut>(mut self, discard: F) -> Self
    where
        F: Fn(UploadedFile, Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = LiveResult> + Send + 'static,
    {
        self.discard = Some(Arc::new(move |file, viewer| {
            Box::pin(discard(file, viewer))
        }));
        self
    }

    pub(crate) async fn upload_with_context(
        &self,
        request: UploadRequest,
        context: UploadCtx,
    ) -> LiveResult<UploadedFile> {
        let fut = (self.upload)(request, context.clone());
        CURRENT_UPLOAD_CTX.scope(context, fut).await
    }

    /// 没有注册 `on_import` 时为 `None`。
    pub(crate) async fn import_with_context(
        &self,
        request: ImportRequest,
        context: UploadCtx,
    ) -> Option<LiveResult<UploadedFile>> {
        let import = self.import.as_ref()?;
        let future = import(request);
        Some(CURRENT_UPLOAD_CTX.scope(context, future).await)
    }

    pub(crate) async fn discard(&self, file: UploadedFile, viewer: Viewer) -> LiveResult {
        match &self.discard {
            Some(discard) => discard(file, viewer).await,
            None => Ok(()),
        }
    }
}

/// token 必须是一条相对的、以斜杠分段的引用：越权读取都靠绝对路径、`..`、盘符、反斜杠或 URL scheme 起手，这里把这几类形状一次性挡掉。
#[cfg(feature = "sdui")]
pub(crate) fn safe_token(token: &str) -> bool {
    if token.is_empty() || token.len() > 4096 {
        return false;
    }
    if token
        .bytes()
        .any(|byte| byte.is_ascii_control() || byte == b'\\')
    {
        return false;
    }
    if token.starts_with('/') || token.starts_with('~') {
        return false;
    }
    if scheme_prefixed(token) || percent_escaped(token) {
        return false;
    }
    token
        .split('/')
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// 首段带冒号就可能被当成 scheme 或盘符：`javascript:`、`data:`、`C:` 都从这里起手。
#[cfg(feature = "sdui")]
fn scheme_prefixed(token: &str) -> bool {
    token
        .split('/')
        .next()
        .is_some_and(|first| first.contains(':'))
}

/// 百分号转义会在下游解码后还原成 `..` 或分隔符，因此在这里就整体拒绝。
#[cfg(feature = "sdui")]
fn percent_escaped(token: &str) -> bool {
    let lowered = token.to_ascii_lowercase();
    ["%2e", "%2f", "%5c", "%00"]
        .iter()
        .any(|escape| lowered.contains(escape))
}
