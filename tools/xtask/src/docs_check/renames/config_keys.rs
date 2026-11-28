//! 配置键、公开常量与限额字段按 NAMING 第 5 节的时间词改名：`ttl` 只留给存储记录的到期，凭据有效期写 `*_lifetime`，闲置期限写 `*_idle_timeout`。

#[rustfmt::skip]
pub(super) const RENAMES: &[(&str, &str, &str)] = &[
    ("challenge_ttl", "challenge_lifetime", "time-word-config-keys"),
    ("KXED__FLY__ACCOUNTS__CHALLENGE_TTL", "KXED__FLY__ACCOUNTS__CHALLENGE_LIFETIME", "time-word-config-keys"),
    ("LOGIN_CHALLENGE_TTL", "LOGIN_CHALLENGE_LIFETIME", "time-word-config-keys"),
    ("connection_ttl", "connection_idle_timeout", "time-word-config-keys"),
    ("KXED__LIVECELL__FORWARD__CONNECTION_TTL", "KXED__LIVECELL__FORWARD__CONNECTION_IDLE_TIMEOUT", "time-word-config-keys"),
    ("TOTP_SETUP_TTL", "TOTP_SETUP_LIFETIME", "credential-lifetime-names"),
    ("RECENT_AUTH_TTL", "RECENT_AUTH_LIFETIME", "credential-lifetime-names"),
    ("resume_ttl", "resume_idle_timeout", "credential-lifetime-names"),
    ("unconnected_ttl", "unconnected_idle_timeout", "credential-lifetime-names"),
];
