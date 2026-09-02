use crate::{Assets, Html};
use std::fmt::{Display, Formatter};
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub struct LivewireLimits {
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
    pub max_retired_events: usize,
    pub max_notifications_per_session: usize,
    pub notification_channel_capacity: usize,
    pub resume_ttl: Duration,
    pub sweep_interval: Duration,
    /// 活跃连接被视为存活的窗口；本地连接每帧刷新，远端连接由宿主 keepalive 刷新。
    pub connection_ttl: Duration,
    /// page root 内 store 快照 JSON 的字节预算，超出时省略该块并标记 truncated。
    pub max_store_bytes: usize,
    /// 转发上传在 owner 侧挂起的凭据票据上限。
    pub max_pending_uploads: usize,
}

impl Default for LivewireLimits {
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
            max_retired_events: 4096,
            max_notifications_per_session: 128,
            notification_channel_capacity: 128,
            resume_ttl: Duration::from_secs(300),
            sweep_interval: Duration::from_secs(30),
            connection_ttl: Duration::from_secs(30),
            max_store_bytes: 256 * 1024,
            max_pending_uploads: 256,
        }
    }
}

impl LivewireLimits {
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
            ("max_retired_events", self.max_retired_events),
            (
                "max_notifications_per_session",
                self.max_notifications_per_session,
            ),
            (
                "notification_channel_capacity",
                self.notification_channel_capacity,
            ),
            ("max_store_bytes", self.max_store_bytes),
            ("max_pending_uploads", self.max_pending_uploads),
        ] {
            if value == 0 {
                return Err(format!("Livewire {name} must be greater than zero"));
            }
        }
        if self.max_request_bytes > crate::MAX_CLIENT_MESSAGE_BYTES {
            return Err(format!(
                "Livewire max_request_bytes must not exceed {}",
                crate::MAX_CLIENT_MESSAGE_BYTES
            ));
        }
        if self.max_upload_bytes > 64 * 1024 * 1024 {
            return Err("Livewire max_upload_bytes must not exceed 67108864".to_string());
        }
        if self.max_response_bytes > crate::MAX_BROWSER_RESPONSE_BYTES {
            return Err(format!(
                "Livewire max_response_bytes must not exceed {}",
                crate::MAX_BROWSER_RESPONSE_BYTES
            ));
        }
        if self.max_response_bytes < 8 * 1024 {
            return Err("Livewire max_response_bytes must be at least 8192".to_string());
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
                return Err(format!("Livewire {name} must not exceed {limit}"));
            }
        }
        if self.max_html_bytes > self.max_response_bytes {
            return Err("Livewire max_html_bytes must not exceed max_response_bytes".to_string());
        }
        if self.max_websocket_chunks > crate::MAX_BROWSER_RESPONSE_CHUNKS {
            return Err(format!(
                "Livewire max_websocket_chunks must not exceed {}",
                crate::MAX_BROWSER_RESPONSE_CHUNKS
            ));
        }
        for (name, value) in [
            ("resume_ttl", self.resume_ttl),
            ("sweep_interval", self.sweep_interval),
            ("connection_ttl", self.connection_ttl),
        ] {
            if value.is_zero() {
                return Err(format!("Livewire {name} must be greater than zero"));
            }
        }
        if self.max_store_bytes > self.max_html_bytes {
            return Err("Livewire max_store_bytes must not exceed max_html_bytes".to_string());
        }
        Ok(())
    }
}

pub struct MountedPage {
    pub page: String,
    pub connection: String,
    pub csrf: String,
    pub session: String,
    pub revision: u64,
    pub html: Html,
    pub topics: Vec<String>,
    pub assets: Assets,
}

#[derive(Debug, PartialEq, Eq)]
pub enum MountError {
    InvalidPath,
    DuplicatePath(String),
    AmbiguousPath {
        path: String,
        existing: String,
    },
    NotFound,
    Capacity,
    Draining,
    /// 宿主归址不可用：宁可不创建 page，也不创建无法被集群归址的 page。
    Addressing,
    TooManyTopics,
    PrivateTopicUnauthorized,
    Entropy,
    TokenCollision,
    SessionUnauthorized,
    SessionUnavailable,
    ResourceLimit {
        resource: &'static str,
        limit: usize,
    },
    Component(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum RuntimeError {
    PageNotFound,
    Unauthorized,
    Revision {
        expected: u64,
        actual: u64,
    },
    UnsupportedKind,
    EventIdConflict,
    ConnectRequired,
    Entropy,
    SessionNotFound,
    TokenCollision,
    /// 宿主归址不可用：无法铸造可路由 session token 时阻止 session 创建。
    Addressing,
    NotificationNotFound,
    InvalidNotification,
    InvalidNavigation,
    InvalidMessage,
    InvalidUpload,
    UploadUnavailable,
    /// handler 已写完字节后才发现 page 被替换；可重试会产生重复上传副作用，故独立于 PageNotFound。
    UploadRaced,
    Upload(String),
    InvalidResponse(&'static str),
    ResourceLimit {
        resource: &'static str,
        limit: usize,
    },
    Serialization(String),
    Navigation(MountError),
    Component(String),
}

macro_rules! display_debug {
    ($type:ty) => {
        impl Display for $type {
            fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
                write!(formatter, "{self:?}")
            }
        }

        impl std::error::Error for $type {}
    };
}

display_debug!(MountError);
display_debug!(RuntimeError);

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
    if !url.starts_with('/') || url.starts_with("//") || url.contains('#') {
        return Err(RuntimeError::InvalidNavigation);
    }
    Ok(match url.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (url, None),
    })
}
