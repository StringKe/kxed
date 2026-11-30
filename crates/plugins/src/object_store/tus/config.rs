use super::TusError;
use std::time::Duration;

/// S3 与 Cloudflare R2 要求的最小分片大小（5 MiB）。
pub const MIN_PART_SIZE_BYTES: u64 = 5 * 1024 * 1024;
/// 默认分片大小（8 MiB）。
pub const DEFAULT_PART_SIZE_BYTES: u64 = 8 * 1024 * 1024;
/// 默认单文件最大允许大小（5 GiB）。
pub const DEFAULT_MAX_SIZE_BYTES: u64 = 5 * 1024 * 1024 * 1024;
/// 默认单次 `PATCH` 请求体上限（64 MiB）。
pub const DEFAULT_MAX_PATCH_BYTES: u64 = 64 * 1024 * 1024;
/// 默认未完成会话有效期（24 小时）。
pub const DEFAULT_SESSION_LIFETIME: Duration = Duration::from_secs(24 * 3600);
/// 默认暂存尾块与本机临时文件前缀。
pub const DEFAULT_STAGING_PREFIX: &str = ".tus-staging";
/// 默认同一上传会话写锁租约。
pub const DEFAULT_LOCK_LEASE: Duration = Duration::from_secs(60);
/// 默认并发 `PATCH` 等待写锁上限。
pub const DEFAULT_LOCK_WAIT: Duration = Duration::from_secs(5);

/// TUS 1.0 断点续传服务配置。
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct TusConfig {
    /// 单个上传允许的最大字节数，对应 `Tus-Max-Size`。
    pub max_size: u64,
    /// Multipart 分片固定大小；生产校验要求 `>= 5 MiB` 以满足 S3 与 R2 约束。
    pub part_size: u64,
    /// 单次 `PATCH` 请求体允许的最大字节数，避免超大请求撑爆单进程内存。
    pub max_patch_bytes: u64,
    /// 未完成上传会话的有效期，超时后拒绝续传并由 `sweep_expired` 回收。
    pub session_lifetime: Duration,
    /// 对象存储暂存尾块前缀与本机目录临时文件子目录名。
    pub staging_prefix: String,
    /// 路由挂载路径（如 `"/uploads"`），用于生成 `201 Created` 的 `Location`；留空时按请求 `OriginalUri` 推导。
    pub mount_path: String,
    /// 单会话写锁租约时长。
    pub lock_lease: Duration,
    /// 并发 `PATCH` 等待写锁的上限时长。
    pub lock_wait: Duration,
}

impl Default for TusConfig {
    fn default() -> Self {
        Self {
            max_size: DEFAULT_MAX_SIZE_BYTES,
            part_size: DEFAULT_PART_SIZE_BYTES,
            max_patch_bytes: DEFAULT_MAX_PATCH_BYTES,
            session_lifetime: DEFAULT_SESSION_LIFETIME,
            staging_prefix: DEFAULT_STAGING_PREFIX.to_owned(),
            mount_path: String::new(),
            lock_lease: DEFAULT_LOCK_LEASE,
            lock_wait: DEFAULT_LOCK_WAIT,
        }
    }
}

impl TusConfig {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_max_size(mut self, bytes: u64) -> Self {
        self.max_size = bytes;
        self
    }

    #[must_use]
    pub fn with_part_size(mut self, bytes: u64) -> Self {
        self.part_size = bytes;
        self
    }

    #[must_use]
    pub fn with_max_patch_bytes(mut self, bytes: u64) -> Self {
        self.max_patch_bytes = bytes;
        self
    }

    #[must_use]
    pub fn with_session_lifetime(mut self, lifetime: Duration) -> Self {
        self.session_lifetime = lifetime;
        self
    }

    #[must_use]
    pub fn with_staging_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.staging_prefix = prefix.into();
        self
    }

    #[must_use]
    pub fn with_mount_path(mut self, path: impl Into<String>) -> Self {
        self.mount_path = path.into();
        self
    }

    #[must_use]
    pub fn with_lock_lease(mut self, lease: Duration) -> Self {
        self.lock_lease = lease;
        self
    }

    #[must_use]
    pub fn with_lock_wait(mut self, wait: Duration) -> Self {
        self.lock_wait = wait;
        self
    }

    /// 校验生产配置约束：S3 与 R2 均要求除末片外每片不少于 5 MiB。
    pub fn validate(&self) -> Result<(), TusError> {
        self.validate_with_min_part(MIN_PART_SIZE_BYTES)
    }

    pub(crate) fn validate_with_min_part(&self, min_part: u64) -> Result<(), TusError> {
        if self.max_size == 0 {
            return Err(TusError::InvalidConfig(
                "max_size must be at least 1 byte".to_owned(),
            ));
        }
        if self.part_size < min_part {
            return Err(TusError::InvalidConfig(format!(
                "part_size ({}) must be at least {min_part} bytes",
                self.part_size
            )));
        }
        if usize::try_from(self.part_size).is_err() {
            return Err(TusError::InvalidConfig(
                "part_size exceeds addressable memory".to_owned(),
            ));
        }
        if self.max_patch_bytes == 0 {
            return Err(TusError::InvalidConfig(
                "max_patch_bytes must be at least 1 byte".to_owned(),
            ));
        }
        if self.session_lifetime.is_zero() {
            return Err(TusError::InvalidConfig(
                "session_lifetime must be greater than zero".to_owned(),
            ));
        }
        if self.lock_lease.is_zero() {
            return Err(TusError::InvalidConfig(
                "lock_lease must be greater than zero".to_owned(),
            ));
        }
        validate_staging_prefix(&self.staging_prefix)?;
        Ok(())
    }
}

/// 限制暂存前缀为干净的相对路径段，避免拼接出路径遍历或非法对象键。
pub(crate) fn validate_staging_prefix(prefix: &str) -> Result<(), TusError> {
    let trimmed = prefix.trim_matches('/');
    if trimmed.is_empty() || prefix.contains(['\\', ':']) {
        return Err(TusError::InvalidConfig(format!(
            "staging_prefix {prefix:?} must be non-empty relative path segments"
        )));
    }
    for segment in trimmed.split('/') {
        if segment.is_empty() || matches!(segment, "." | "..") {
            return Err(TusError::InvalidConfig(format!(
                "staging_prefix {prefix:?} contains invalid segment {segment:?}"
            )));
        }
    }
    Ok(())
}
