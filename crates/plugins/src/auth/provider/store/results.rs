//! OAuth 2.1 / OIDC 存储层的原子状态转换结果类型。

use crate::auth::provider::{StoredAuthCode, StoredDeviceCode, StoredToken};

/// 原子消费授权码结果：区分正常单次消费、不存在/已过期与**重放攻击**。
#[derive(Clone, Debug)]
pub enum AuthCodeConsumeResult {
    Consumed(Box<StoredAuthCode>),
    Replayed {
        grant_id: String,
        client_id: String,
        subject: String,
    },
    Expired,
    NotFound,
}

/// 原子轮换 Refresh Token 结果：区分正常单次轮换、已撤销/过期与**旧令牌重放**。
#[derive(Clone, Debug)]
pub enum RefreshConsumeResult {
    Consumed(Box<StoredToken>),
    Replayed {
        family_id: String,
        client_id: String,
        subject: Option<String>,
    },
    Revoked,
    Expired,
    NotFound,
}

/// RFC 8628 设备码轮询状态转换结果。
#[derive(Clone, Debug)]
pub enum DevicePollResult {
    Approved(Box<StoredDeviceCode>),
    Pending,
    SlowDown { next_interval_secs: u64 },
    Denied,
    Expired,
    NotFound,
}
