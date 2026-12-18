use crate::{Assets, HydrateManifest, LiveError};
use thiserror::Error;

pub struct MountedPage {
    pub page: String,
    pub connection: String,
    pub csrf: String,
    pub session: String,
    /// mount 时 viewer 的 guard，首屏写入 `data-livecell-guard` 供浏览器回显。
    pub guard: Option<String>,
    /// mount 时 viewer 身份的带密钥哈希，首屏写入 `data-livecell-viewer`，浏览器按它分开存草稿与标签栏记录；匿名与可缓存首屏为空。
    pub viewer_scope: Option<String>,
    pub revision: u64,
    pub html: String,
    pub topics: Vec<String>,
    pub assets: Assets,
    /// 本次首屏渲染通过 `RenderSink::push_asset` 上浮的 `kxed-view` 资源清单。
    pub view_assets: kxed_view::Assets,
    /// 可选：若组件实现 `LiveComponent::snapshot`，携带首屏水合清单供 `kxed-view-patcher` 增量更新。
    pub hydrate: Option<HydrateManifest>,
    /// 组件声明的页面文案，mount 之后抓一次，交给 Layout 决定 `<title>` 与页头。
    pub chrome: crate::PageChrome,
    /// 协商出的语言，首屏写入 `<html lang>`。
    pub locale: crate::Locale,
    /// runtime 自建提示在这个语言下的文案，首屏写到 page root；只有首次 mount 解析，站内导航与重挂为空。
    pub notices: crate::NoticeCopy,
    /// 可缓存首屏：没有注册 page，`page`、`connection`、`csrf` 是占位值，浏览器在第一条命令之前经 remount 挂载。
    pub detached: bool,
}

/// 应用的 `register`、Fly 的路由表与页面导航都会返回它，属于公开错误。
#[non_exhaustive]
#[derive(Debug, Error, PartialEq, Eq)]
pub enum MountError {
    #[error("livecell page path is not a valid mount path")]
    InvalidPath,
    #[error("livecell page path {0} is already mounted")]
    DuplicatePath(String),
    #[error("livecell page path {path} is ambiguous with the already mounted {existing}")]
    AmbiguousPath { path: String, existing: String },
    /// 注册时声明的 procedure 用法与它的描述不符（不存在、kind 不对或是流式），见 `LivecellRuntime::declare_procedure`。
    #[error("{0}")]
    ProcedureMismatch(String),
    #[error("no livecell page is mounted at the requested path")]
    NotFound,
    #[error("the livecell page capacity is exhausted")]
    Capacity,
    #[error("this process is draining and does not mount new livecell pages")]
    Draining,
    /// 宿主归址不可用：宁可不创建 page，也不创建无法被集群归址的 page。
    #[error("livecell page addressing is unavailable")]
    Addressing,
    /// 组件 mount 超过 `command_timeout`：暂时性失败，重试可能成功。
    #[error("the livecell page did not mount within the configured deadline")]
    Timeout,
    #[error("the livecell page subscribes to more topics than the configured limit")]
    TooManyTopics,
    #[error("the system entropy source failed while minting a livecell token")]
    Entropy,
    #[error("a freshly minted livecell token collided with a live one")]
    TokenCollision,
    #[error("the livecell session is not authorized for this page")]
    SessionUnauthorized,
    #[error("the livecell session store is unavailable")]
    SessionUnavailable,
    #[error("livecell {resource} exceeds the limit of {limit}")]
    ResourceLimit {
        resource: &'static str,
        limit: usize,
    },
    /// 组件构造、mount 或首屏渲染失败；kind 决定状态码，`Unavailable` 可重试。
    #[error("livecell component failed: {0}")]
    Component(LiveError),
    /// 请求路径解析到的页面没有声明为可缓存，调用方改走普通首屏。
    #[error("the livecell page at the requested path is not cacheable")]
    NotCacheable,
    /// 可缓存页的输出含按会话、用户或请求变化的内容，或订阅了 topic、登记了后台加载：这些都要求 page 存在，缓存的 HTML 会让不同读者共用同一份状态。
    #[error("the cacheable livecell page {path} {reason}")]
    CacheViolation { path: String, reason: &'static str },
}

#[derive(Debug, Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum RuntimeError {
    #[error("the livecell page is no longer live on this process")]
    PageNotFound,
    #[error("the livecell request is not authorized for this page")]
    Unauthorized,
    /// 宿主拒绝了 navigate/remount 的目标路径：客户端指定的路径不经 HTTP router 授权层。
    #[error("the requested livecell path is not allowed")]
    Forbidden,
    #[error("livecell revision mismatch: expected {expected}, received {actual}")]
    Revision { expected: u64, actual: u64 },
    #[error("the livecell message kind is not supported")]
    UnsupportedKind,
    #[error("the livecell event id has already been used")]
    EventIdConflict,
    #[error("the livecell page must connect before sending this message")]
    ConnectRequired,
    #[error("the system entropy source failed while minting a livecell token")]
    Entropy,
    #[error("the livecell session is unknown or has expired")]
    SessionNotFound,
    #[error("a freshly minted livecell token collided with a live one")]
    TokenCollision,
    /// 宿主归址不可用或转交确知没有执行：无法铸造可路由 session token 时阻止 session 创建，跨节点的通知动作没有路由、对端失联、繁忙或 owner 回 Busy、Draining 时同样如此，重发是安全的。
    #[error("livecell session addressing is unavailable")]
    Addressing,
    #[error("the livecell notification is unknown or has already been consumed")]
    NotificationNotFound,
    #[error("the livecell notification payload is not valid")]
    InvalidNotification,
    #[error("the livecell navigation target is not a valid same-origin path")]
    InvalidNavigation,
    #[error("the livecell message is not valid")]
    InvalidMessage,
    #[error("the livecell upload request is not valid")]
    InvalidUpload,
    #[error("no livecell upload handler is installed")]
    UploadUnavailable,
    /// handler 已写完字节后才发现 page 被替换；可重试会产生重复上传副作用，故独立于 PageNotFound。
    #[error("the livecell page was replaced while the upload was being written")]
    UploadRaced,
    #[error("livecell upload handler failed: {0}")]
    Upload(LiveError),
    #[error("the livecell response is not valid: {0}")]
    InvalidResponse(&'static str),
    #[error("livecell {resource} exceeds the limit of {limit}")]
    ResourceLimit {
        resource: &'static str,
        limit: usize,
    },
    #[error("livecell internal serialization error: {0}")]
    Serialization(String),
    #[error("livecell navigation failed: {0}")]
    Navigation(#[source] MountError),
    #[error("livecell component failed: {0}")]
    Component(LiveError),
    /// 本进程暂时满载或依赖暂不可用：page 命令队列、上传预算与票据表已满、命令超时、导航授权后端不可用，稍后重试即可。
    #[error("livecell {resource} is full")]
    Busy { resource: &'static str },
    /// 命令开始执行后被停机中止：handler 可能已写出副作用，不能当作执行前被拒而重发。
    #[error("the livecell command was interrupted by shutdown and its outcome is unknown")]
    Interrupted,
    /// 跨节点调用已发出但等不到 owner 回执：owner 可能已执行，重发会重复副作用。
    #[error("the livecell owner did not confirm the call in time and its outcome is unknown")]
    OutcomeUnknown,
}

const UNCONFIRMED_MESSAGE: &str =
    "The operation may have taken effect. Check the result before retrying.";

/// 组件里调用 runtime 时 `?` 用它：组件错误原样返回，结局未知的是 `Unconfirmed`，暂时状态是可重试的 `Unavailable`，其余按内部错误；原文只进 source，不上 wire。
impl From<RuntimeError> for LiveError {
    fn from(error: RuntimeError) -> Self {
        match error {
            RuntimeError::Component(live)
            | RuntimeError::Upload(live)
            | RuntimeError::Navigation(MountError::Component(live)) => live,
            unknown @ (RuntimeError::OutcomeUnknown
            | RuntimeError::Interrupted
            | RuntimeError::UploadRaced) => {
                LiveError::unconfirmed(UNCONFIRMED_MESSAGE).with_source(unknown)
            }
            transient @ (RuntimeError::Addressing
            | RuntimeError::Busy { .. }
            | RuntimeError::Navigation(
                MountError::Capacity
                | MountError::Draining
                | MountError::Addressing
                | MountError::Timeout,
            )) => LiveError::unavailable(transient),
            other => LiveError::internal(other),
        }
    }
}

pub(crate) fn opaque_token() -> Result<String, getrandom::Error> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)?;
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        write!(token, "{byte:02x}").expect("writing to String cannot fail");
    }
    Ok(token)
}

pub(super) fn navigation_target(url: &str) -> Result<(&str, Option<&str>), RuntimeError> {
    // 浏览器把路径里的 `\` 当作 `/` 并删掉 TAB/LF/CR，`/\host` 与 `/<TAB>/host` 都会变成站外的 `//host`。
    let path = url.split('?').next().unwrap_or(url);
    if !url.starts_with('/')
        || url.starts_with("//")
        || url.contains('#')
        || url.chars().any(char::is_control)
        || path.contains('\\')
    {
        return Err(RuntimeError::InvalidNavigation);
    }
    Ok(match url.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (url, None),
    })
}
