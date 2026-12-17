use std::net::IpAddr;

/// 签发新认证记录时对同一主体存量活跃记录的处理策略。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoginPolicy {
    /// 保留存量活跃记录，超出 `max_sessions_per_subject` 时拒绝签发。
    #[default]
    Concurrent,
    /// 替换同一 `device` 标签下的存量活跃记录。
    ReplaceDevice,
    /// 替换该主体的全部存量活跃记录。
    ReplaceAll,
    /// 达到并发上限时按创建时间（毫秒精度）从早到晚原子淘汰最旧活跃记录，保证本次签发成功。
    EvictOldest {
        /// 可选的单次并发上限覆写；`None` 使用 guard 默认的 `max_sessions_per_subject`。
        max_concurrent_sessions: Option<usize>,
    },
}

impl LoginPolicy {
    /// 使用 guard 默认 `max_sessions_per_subject` 的淘汰最旧策略。
    pub const fn evict_oldest() -> Self {
        Self::EvictOldest {
            max_concurrent_sessions: None,
        }
    }

    /// 使用指定并发上限的淘汰最旧策略（上限范围 `1..=1_024`）。
    pub const fn evict_oldest_at(max_concurrent_sessions: usize) -> Self {
        Self::EvictOldest {
            max_concurrent_sessions: Some(max_concurrent_sessions),
        }
    }

    pub(crate) const fn effective_limit(self, default_limit: usize) -> usize {
        match self {
            Self::EvictOldest {
                max_concurrent_sessions: Some(limit),
            } => limit,
            _ => default_limit,
        }
    }

    pub(crate) const fn is_evict_oldest(self) -> bool {
        matches!(self, Self::EvictOldest { .. })
    }
}

/// 单次会话登录或令牌签发的可选参数。
#[derive(Clone, Debug)]
pub struct LoginOptions {
    pub device: String,
    /// 令牌允许的权限模式列表；默认 `["*"]` 继承账户完整角色与权限，传空列表则不授予任何权限。
    pub abilities: Vec<String>,
    pub lifetime_secs: Option<u64>,
    pub idle_secs: Option<u64>,
    pub policy: LoginPolicy,
    /// Cookie 登录的「记住我」开关：有效期取 `remember_lifetime` 且不设闲置超时；令牌签发不接受该选项。
    pub remember: bool,
    /// 发起登录的客户端 IP（如 `ctx.client_ip()`）；默认不记录。
    pub ip: Option<IpAddr>,
    /// 登录请求的 `User-Agent`（剥离控制字符并按 256 字节字符边界截断）；默认不记录。
    pub user_agent: Option<String>,
    /// 本次登录实际使用的认证方式（RFC 8176 `amr`，如 `["pwd"]`、`["pwd", "otp"]`、`["tg"]`）。
    pub amr: Vec<String>,
}

impl Default for LoginOptions {
    fn default() -> Self {
        Self {
            device: String::new(),
            abilities: vec!["*".to_owned()],
            lifetime_secs: None,
            idle_secs: None,
            policy: LoginPolicy::default(),
            remember: false,
            ip: None,
            user_agent: None,
            amr: Vec::new(),
        }
    }
}
