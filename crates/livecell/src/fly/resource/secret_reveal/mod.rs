//! 绑定当前操作者会话的一次性密文回显存储（Take-Once + 短 TTL 过期）。
//! 业务在 `create` 或自定义 `ResourceAction` 签发密文后写入，页面渲染前按同一 `Viewer` 原子取出并销毁。

mod render;
#[cfg(test)]
mod tests;

pub use render::SecretReveal;
pub(crate) use render::render_secret_reveal;

use crate::live::ViewerSession;
use crate::sdui::Viewer;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 一次性密文未读取时的默认存活时间；超时后自动清理。
pub const DEFAULT_SECRET_TTL: Duration = Duration::from_secs(60);

/// 单个 `SecretRevealStore` 最多保留的待回显密文条目数，防止异常写入导致内存无限增长。
pub const MAX_PENDING_SECRETS: usize = 1024;

/// Fly Resource 页面关闭当前一次性密文回显卡片的内置动作名。
pub const ACTION_DISMISS_SECRET: &str = "$resource.dismiss_secret";

/// 绑定到当前操作者认证会话的隔离键。
/// 需要非空主体和已绑定的登录会话。不同设备、不同登录方式之间不能代取。
#[derive(Clone, PartialEq, Eq, Hash)]
struct SecretViewerKey {
    guard: Option<Arc<str>>,
    subject: Arc<str>,
    session: ViewerSession,
    result: Option<Arc<str>>,
    tenant: Option<Arc<str>>,
    impersonator: Option<Arc<str>>,
}

impl SecretViewerKey {
    fn from_viewer(viewer: &Viewer) -> Option<Self> {
        let subject = viewer.subject().filter(|value| !value.is_empty())?;
        Some(Self {
            guard: viewer.guard().map(Arc::from),
            subject: Arc::from(subject),
            session: viewer.reveal_session()?,
            result: viewer.pending_result(),
            tenant: viewer.tenant().map(Arc::from),
            impersonator: viewer.impersonator().map(Arc::from),
        })
    }
}

impl fmt::Debug for SecretViewerKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SecretViewerKey")
            .field("guard", &self.guard)
            .field("subject", &self.subject)
            .field("auth_session", &"[REDACTED]")
            .field("tenant", &self.tenant)
            .field("impersonator", &self.impersonator)
            .finish()
    }
}

/// 一次性回显的明文载荷与展示文案；自定义 `Debug` 输出 `[REDACTED]`，`Drop` 时清零明文缓冲区。
#[derive(Clone, PartialEq, Eq)]
pub struct OneTimeSecret {
    secret: String,
    title: Option<String>,
    warning: Option<String>,
    label: Option<String>,
    copy_label: Option<String>,
    dismiss_label: Option<String>,
    modal: bool,
}

impl OneTimeSecret {
    /// 构造一次性密文载荷；文案均可选，缺省使用 Fly 三语内置安全提示。
    pub fn new(secret: impl Into<String>) -> Self {
        Self {
            secret: secret.into(),
            title: None,
            warning: None,
            label: None,
            copy_label: None,
            dismiss_label: None,
            modal: false,
        }
    }

    value_builders! {
        title(title: impl Into<String>) => title = Some(title.into());
        warning(warning: impl Into<String>) => warning = Some(warning.into());
        label(label: impl Into<String>) => label = Some(label.into());
        copy_label(label: impl Into<String>) => copy_label = Some(label.into());
        dismiss_label(label: impl Into<String>) => dismiss_label = Some(label.into());
        /// 改用居中弹窗、大字显示，适合要念给别人或抄写的短码；缺省是页面顶部的卡片。只能点确认按钮关闭，按 Esc 与点遮罩都会被拦下。
        modal() => modal = true;
    }

    /// 显式读取明文，仅供渲染回显卡片与一次性复制使用。
    pub fn expose(&self) -> &str {
        &self.secret
    }

    pub fn title_text(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn warning_text(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    pub fn label_text(&self) -> Option<&str> {
        self.label.as_deref()
    }

    pub fn copy_label_text(&self) -> Option<&str> {
        self.copy_label.as_deref()
    }

    pub fn dismiss_label_text(&self) -> Option<&str> {
        self.dismiss_label.as_deref()
    }

    /// 是否用弹窗大字显示。自己转存 `OneTimeSecret` 的应用要连同文案一起保存。
    pub const fn is_modal(&self) -> bool {
        self.modal
    }
}

impl fmt::Debug for OneTimeSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OneTimeSecret")
            .field("title", &self.title)
            .field("label", &self.label)
            .field("secret", &"[REDACTED]")
            .finish()
    }
}

impl Drop for OneTimeSecret {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.secret).into_bytes();
        bytes.fill(0);
    }
}

struct StoredSecret {
    secret: OneTimeSecret,
    expires_at: Instant,
}

/// 进程内按操作者会话隔离的一次性密文存储（Take-Once + TTL 自动过期）。
/// 可直接作为字段嵌入 `ResourceContract` 实现并在 `secret_reveal(&self)` 返回其引用。
#[derive(Clone)]
pub struct SecretRevealStore {
    ttl: Duration,
    entries: Arc<Mutex<HashMap<SecretViewerKey, StoredSecret>>>,
}

impl Default for SecretRevealStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SecretRevealStore {
    /// 使用默认 60 秒 TTL 构造存储。
    pub fn new() -> Self {
        Self::with_ttl(DEFAULT_SECRET_TTL)
    }

    /// 使用自定义 TTL 构造存储；零时长会被收敛为至少 1 毫秒，避免所有写入立刻失效。
    pub fn with_ttl(ttl: Duration) -> Self {
        let ttl = if ttl.is_zero() {
            Duration::from_millis(1)
        } else {
            ttl
        };
        Self {
            ttl,
            entries: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// 在创建或轮换密钥前检查当前登录是否支持一次性展示。写入后仍应检查 `put` 的结果。
    pub fn can_reveal(viewer: &Viewer) -> bool {
        SecretViewerKey::from_viewer(viewer).is_some()
    }

    /// 按当前登录和当前命令存入一次性密文。未登录、缺少密文或无法分配结果编号时返回 `false`。
    pub fn put(&self, viewer: &Viewer, secret: OneTimeSecret) -> bool {
        self.put_at(viewer, secret, Instant::now())
    }

    /// 原子取出并销毁本次操作的一次性密文。已过期、已读取或登录与操作不匹配时返回 `None`。
    pub fn take(&self, viewer: &Viewer) -> Option<OneTimeSecret> {
        self.take_at(viewer, Instant::now())
    }

    /// 主动销毁当前操作者会话下尚未读取的密文。
    pub fn clear(&self, viewer: &Viewer) {
        if let Some(key) = SecretViewerKey::from_viewer(viewer) {
            let mut entries = self.lock();
            entries.remove(&key);
        }
    }

    /// 清理过期条目后返回当前待读取条目数量。
    pub fn len(&self) -> usize {
        self.len_at(Instant::now())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn put_at(&self, viewer: &Viewer, secret: OneTimeSecret, now: Instant) -> bool {
        if secret.expose().is_empty() || !viewer.prepare_result() {
            return false;
        }
        let Some(key) = SecretViewerKey::from_viewer(viewer) else {
            return false;
        };
        let mut entries = self.lock();
        prune_expired(&mut entries, now);
        if entries.len() >= MAX_PENDING_SECRETS
            && !entries.contains_key(&key)
            && let Some(oldest_key) = entries
                .iter()
                .min_by_key(|(_, stored)| stored.expires_at)
                .map(|(candidate, _)| candidate.clone())
        {
            entries.remove(&oldest_key);
        }
        entries.insert(
            key,
            StoredSecret {
                secret,
                expires_at: now + self.ttl,
            },
        );
        true
    }

    pub(crate) fn take_at(&self, viewer: &Viewer, now: Instant) -> Option<OneTimeSecret> {
        let key = SecretViewerKey::from_viewer(viewer)?;
        let mut entries = self.lock();
        prune_expired(&mut entries, now);
        entries.remove(&key).map(|stored| stored.secret)
    }

    pub(crate) fn len_at(&self, now: Instant) -> usize {
        let mut entries = self.lock();
        prune_expired(&mut entries, now);
        entries.len()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<SecretViewerKey, StoredSecret>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl fmt::Debug for SecretRevealStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SecretRevealStore")
            .field("ttl", &self.ttl)
            .field("pending", &self.len())
            .finish()
    }
}

fn prune_expired(entries: &mut HashMap<SecretViewerKey, StoredSecret>, now: Instant) {
    entries.retain(|_, stored| stored.expires_at > now);
}
