use crate::{Assets, Html};
use std::time::Duration;
use thiserror::Error;

#[derive(Clone, Copy, Debug)]
pub struct LivecellLimits {
    pub max_pages: usize,
    pub max_pages_per_session: usize,
    pub max_topics_per_page: usize,
    pub max_request_bytes: usize,
    pub max_upload_bytes: usize,
    pub max_response_bytes: usize,
    pub max_html_bytes: usize,
    pub max_operations_per_message: usize,
    pub max_returns_per_response: usize,
    pub max_effects_per_response: usize,
    pub max_assets_per_response: usize,
    pub max_dispatches_per_response: usize,
    pub max_websocket_chunks: usize,
    pub max_dedup_events: usize,
    /// 单 page processed 环的请求加响应序列化字节上限。去重只需覆盖浏览器重放窗口内的最近几条，
    /// 它乘以 `max_pages` 约为进程为去重常驻的内存上界；超出时淘汰最旧条目，最新一条总保留。
    pub max_processed_bytes: usize,
    pub max_retired_events: usize,
    /// 全局 retired 与 remount 回放环各自保存的请求加响应序列化字节上限，淘汰规则同上。
    pub max_replay_bytes: usize,
    pub max_notifications_per_session: usize,
    pub notification_channel_capacity: usize,
    pub resume_ttl: Duration,
    pub sweep_interval: Duration,
    /// 活跃连接被视为存活的窗口；本地连接每帧刷新，远端连接由宿主 keepalive 刷新。
    pub connection_ttl: Duration,
    /// 每个 page 的 field store 序列化字节上限；会越过它的写入整条拒绝，store 不变。
    pub max_field_store_bytes: usize,
    /// 单 page 同时在途的命令数（含持锁执行的一条），超出直接回 Busy，慢 page 的锁队列因此有界。
    pub max_queued_commands_per_page: usize,
    /// 全进程已申报、尚未交还的上传 body 字节，读 body 之前预留，handler 结束后释放。
    pub max_inflight_upload_bytes: usize,
}

impl Default for LivecellLimits {
    fn default() -> Self {
        Self {
            max_pages: 4096,
            max_pages_per_session: 32,
            max_topics_per_page: 64,
            max_request_bytes: crate::MAX_CLIENT_MESSAGE_BYTES,
            max_upload_bytes: 32 * 1024 * 1024,
            max_response_bytes: crate::DEFAULT_MAX_RESPONSE_BYTES,
            max_html_bytes: crate::DEFAULT_MAX_HTML_BYTES,
            max_operations_per_message: crate::DEFAULT_MAX_OPERATIONS,
            max_returns_per_response: crate::MAX_BROWSER_RETURNS,
            max_effects_per_response: crate::MAX_BROWSER_EFFECTS,
            max_assets_per_response: crate::MAX_BROWSER_ASSETS,
            max_dispatches_per_response: crate::MAX_BROWSER_DISPATCHES,
            max_websocket_chunks: crate::MAX_BROWSER_RESPONSE_CHUNKS,
            max_dedup_events: 128,
            max_processed_bytes: 1024 * 1024,
            max_retired_events: 4096,
            max_replay_bytes: 64 * 1024 * 1024,
            max_notifications_per_session: 128,
            notification_channel_capacity: 128,
            resume_ttl: Duration::from_secs(300),
            sweep_interval: Duration::from_secs(30),
            connection_ttl: Duration::from_secs(30),
            max_field_store_bytes: 1024 * 1024,
            max_queued_commands_per_page: 8,
            max_inflight_upload_bytes: 256 * 1024 * 1024,
        }
    }
}

impl LivecellLimits {
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("max_pages", self.max_pages),
            ("max_pages_per_session", self.max_pages_per_session),
            ("max_topics_per_page", self.max_topics_per_page),
            ("max_request_bytes", self.max_request_bytes),
            ("max_upload_bytes", self.max_upload_bytes),
            ("max_response_bytes", self.max_response_bytes),
            ("max_html_bytes", self.max_html_bytes),
            (
                "max_operations_per_message",
                self.max_operations_per_message,
            ),
            ("max_returns_per_response", self.max_returns_per_response),
            ("max_effects_per_response", self.max_effects_per_response),
            ("max_assets_per_response", self.max_assets_per_response),
            (
                "max_dispatches_per_response",
                self.max_dispatches_per_response,
            ),
            ("max_websocket_chunks", self.max_websocket_chunks),
            ("max_dedup_events", self.max_dedup_events),
            ("max_processed_bytes", self.max_processed_bytes),
            ("max_retired_events", self.max_retired_events),
            ("max_replay_bytes", self.max_replay_bytes),
            (
                "max_notifications_per_session",
                self.max_notifications_per_session,
            ),
            (
                "notification_channel_capacity",
                self.notification_channel_capacity,
            ),
            ("max_field_store_bytes", self.max_field_store_bytes),
            (
                "max_queued_commands_per_page",
                self.max_queued_commands_per_page,
            ),
        ] {
            if value == 0 {
                return Err(format!("Livecell {name} must be greater than zero"));
            }
        }
        if self.max_request_bytes > crate::MAX_CLIENT_MESSAGE_BYTES {
            return Err(format!(
                "Livecell max_request_bytes must not exceed {}",
                crate::MAX_CLIENT_MESSAGE_BYTES
            ));
        }
        if self.max_upload_bytes > 64 * 1024 * 1024 {
            return Err("Livecell max_upload_bytes must not exceed 67108864".to_string());
        }
        if self.max_inflight_upload_bytes < self.max_upload_bytes {
            return Err(
                "Livecell max_inflight_upload_bytes must be >= max_upload_bytes".to_string(),
            );
        }
        if self.max_response_bytes > crate::MAX_BROWSER_RESPONSE_BYTES {
            return Err(format!(
                "Livecell max_response_bytes must not exceed {}",
                crate::MAX_BROWSER_RESPONSE_BYTES
            ));
        }
        if self.max_response_bytes < 8 * 1024 {
            return Err("Livecell max_response_bytes must be at least 8192".to_string());
        }
        for (name, value, limit) in [
            (
                "max_html_bytes",
                self.max_html_bytes,
                crate::MAX_BROWSER_HTML_BYTES,
            ),
            (
                "max_operations_per_message",
                self.max_operations_per_message,
                crate::MAX_BROWSER_OPERATIONS,
            ),
            (
                "max_returns_per_response",
                self.max_returns_per_response,
                crate::MAX_BROWSER_RETURNS,
            ),
            (
                "max_effects_per_response",
                self.max_effects_per_response,
                crate::MAX_BROWSER_EFFECTS,
            ),
            (
                "max_assets_per_response",
                self.max_assets_per_response,
                crate::MAX_BROWSER_ASSETS,
            ),
            (
                "max_dispatches_per_response",
                self.max_dispatches_per_response,
                crate::MAX_BROWSER_DISPATCHES,
            ),
        ] {
            if value > limit {
                return Err(format!("Livecell {name} must not exceed {limit}"));
            }
        }
        if self.max_html_bytes > self.max_response_bytes {
            return Err("Livecell max_html_bytes must not exceed max_response_bytes".to_string());
        }
        if self.max_websocket_chunks > crate::MAX_BROWSER_RESPONSE_CHUNKS {
            return Err(format!(
                "Livecell max_websocket_chunks must not exceed {}",
                crate::MAX_BROWSER_RESPONSE_CHUNKS
            ));
        }
        for (name, value) in [
            ("resume_ttl", self.resume_ttl),
            ("sweep_interval", self.sweep_interval),
            ("connection_ttl", self.connection_ttl),
        ] {
            if value.is_zero() {
                return Err(format!("Livecell {name} must be greater than zero"));
            }
        }
        Ok(())
    }
}

pub struct MountedPage {
    pub page: String,
    pub connection: String,
    pub csrf: String,
    pub session: String,
    /// mount 时 viewer 的 guard，首屏写入 `data-livecell-guard` 供浏览器回显。
    pub guard: Option<String>,
    pub revision: u64,
    pub html: Html,
    pub topics: Vec<String>,
    pub assets: Assets,
    /// 组件声明的页面文案，mount 之后抓一次，交给 Layout 决定 `<title>` 与页头。
    pub chrome: crate::PageChrome,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MountError {
    #[error("livecell page path is not a valid mount path")]
    InvalidPath,
    #[error("livecell page path {0} is already mounted")]
    DuplicatePath(String),
    #[error("livecell page path {path} is ambiguous with the already mounted {existing}")]
    AmbiguousPath { path: String, existing: String },
    #[error("no livecell page is mounted at the requested path")]
    NotFound,
    #[error("the requested livecell page is not allowed")]
    Forbidden,
    #[error("the livecell page capacity is exhausted")]
    Capacity,
    #[error("this process is draining and does not mount new livecell pages")]
    Draining,
    /// 宿主归址不可用：宁可不创建 page，也不创建无法被集群归址的 page。
    #[error("livecell page addressing is unavailable")]
    Addressing,
    #[error("the livecell page subscribes to more topics than the configured limit")]
    TooManyTopics,
    #[error("the livecell page is not authorized for the requested private topic")]
    PrivateTopicUnauthorized,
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
    #[error("livecell component failed: {0}")]
    Component(String),
}

#[derive(Debug, Error, PartialEq, Eq)]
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
    /// 宿主归址不可用：无法铸造可路由 session token 时阻止 session 创建。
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
    Upload(String),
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
    Component(String),
    /// 本进程暂时满载：page 命令队列或上传字节预算已满，稍后重试即可。
    #[error("livecell {resource} is full")]
    Busy { resource: &'static str },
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
