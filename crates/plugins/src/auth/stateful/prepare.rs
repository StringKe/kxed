use super::model::bounded_user_agent;
use super::{
    now, now_ms, token, AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, AuthSessions,
    LoginOptions, StoredAuthSession,
};

impl AuthSessions {
    /// 按 guard 配置与本次选项算出期限并校验输入，得到待写入的记录。
    /// 「记住我」只对 cookie 登录有意义：上限换成 `remember_lifetime`，缺省不闲置过期。
    pub(super) fn prepare(
        &self,
        principal: AuthPrincipal,
        kind: AuthKind,
        options: &LoginOptions,
    ) -> Result<StoredAuthSession, AuthError> {
        principal.validate(&self.guard, self.actor_id)?;
        let max_lifetime = match (kind, options.remember) {
            (AuthKind::Token, false) => self.config.token_lifetime.as_secs(),
            (AuthKind::Token, true) => return Err(AuthError::Invalid),
            (AuthKind::Session, false) => self.config.session_lifetime.as_secs(),
            (AuthKind::Session, true) => self.config.remember_lifetime.as_secs(),
        };
        let lifetime = options.lifetime_secs.unwrap_or(max_lifetime);
        let idle = options.idle_secs.unwrap_or(match kind {
            AuthKind::Session if !options.remember => {
                self.config.session_idle_timeout.as_secs().min(lifetime)
            }
            _ => 0,
        });
        let mut abilities = std::collections::HashSet::new();
        if lifetime == 0
            || lifetime > max_lifetime
            || idle > lifetime
            || options.device.len() > 128
            || options.device.bytes().any(|byte| byte.is_ascii_control())
            || options.abilities.len() > 64
            || options.abilities.iter().any(|ability| {
                ability.is_empty()
                    || ability.len() > 128
                    || ability
                        .bytes()
                        .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
                    || !abilities.insert(ability)
            })
        {
            return Err(AuthError::Invalid);
        }
        let mut amr = Vec::with_capacity(options.amr.len());
        let mut amr_seen = std::collections::HashSet::new();
        for method in &options.amr {
            let trimmed = method.trim();
            if trimmed.is_empty()
                || trimmed.len() > 32
                || trimmed
                    .bytes()
                    .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
            {
                return Err(AuthError::Invalid);
            }
            if amr_seen.insert(trimmed.to_owned()) {
                amr.push(trimmed.to_owned());
            }
        }
        if amr.len() > 16 {
            return Err(AuthError::Invalid);
        }
        let now = now()?;
        let created_at_ms = now_ms()?;
        Ok(StoredAuthSession {
            info: AuthSessionInfo {
                id: token::random_id()?,
                guard: self.guard.clone(),
                subject: principal.subject.clone(),
                tenant: principal.tenant.clone(),
                kind,
                device: options.device.clone(),
                abilities: options.abilities.clone(),
                created_at: now,
                created_at_ms,
                expires_at: now + lifetime as i64,
                last_seen_at: now,
                idle_secs: idle,
                remember: options.remember,
                impersonator: principal
                    .impersonator()
                    .map(|operator| operator.subject.clone()),
                ip: options.ip,
                user_agent: options.user_agent.as_deref().and_then(bounded_user_agent),
                amr,
            },
            principal,
            token_hash: None,
            cookie_id: None,
        })
    }
}
