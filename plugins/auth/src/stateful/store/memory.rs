use super::{replaced, AuthStore};
use crate::{AuthAudit, AuthError, AuthFuture, LoginPolicy, RevokeScope, StoredAuthSession};
use std::{collections::HashMap, sync::Mutex};

/// 进程内存储不保留审计列，撤销与替换直接删除记录。
pub struct MemoryAuthStore {
    sessions: Mutex<HashMap<String, StoredAuthSession>>,
    capacity: usize,
}

impl MemoryAuthStore {
    pub fn new(capacity: usize) -> Result<Self, AuthError> {
        if capacity == 0 {
            return Err(AuthError::Invalid);
        }
        Ok(Self {
            sessions: Mutex::new(HashMap::new()),
            capacity,
        })
    }
}

impl AuthStore for MemoryAuthStore {
    fn health(&self) -> AuthFuture<'_, ()> {
        Box::pin(async {
            if self.sessions.is_poisoned() {
                Err(AuthError::Unavailable)
            } else {
                Ok(())
            }
        })
    }

    fn issue<'a>(
        &'a self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, ()> {
        Box::pin(async move {
            let now = audit.now;
            if !(1..=1_024).contains(&limit) || !session.active(now) {
                return Err(AuthError::Invalid);
            }
            let mut records = self.sessions.lock().map_err(|_| AuthError::Unavailable)?;
            records.retain(|_, record| record.active(now));
            let count = records
                .values()
                .filter(|record| {
                    record.principal.subject == session.principal.subject
                        && !replaced(policy, record, &session)
                })
                .count();
            let replaced_count = records
                .values()
                .filter(|record| replaced(policy, record, &session))
                .count();
            if count >= limit
                || records.len() - replaced_count >= self.capacity
                || records.contains_key(&session.info.id)
            {
                return Err(AuthError::Capacity);
            }
            records.retain(|_, record| !replaced(policy, record, &session));
            records.insert(session.info.id.clone(), session);
            Ok(())
        })
    }

    fn replace<'a>(
        &'a self,
        current: &'a str,
        session: StoredAuthSession,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, bool> {
        Box::pin(async move {
            let now = audit.now;
            if !session.active(now) {
                return Err(AuthError::Invalid);
            }
            let mut records = self.sessions.lock().map_err(|_| AuthError::Unavailable)?;
            if !records.get(current).is_some_and(|record| {
                record.active(now) && record.principal.subject == session.principal.subject
            }) {
                return Ok(false);
            }
            if records.contains_key(&session.info.id) {
                return Err(AuthError::Capacity);
            }
            records.remove(current);
            records.insert(session.info.id.clone(), session);
            Ok(true)
        })
    }

    fn rebind<'a>(
        &'a self,
        id: &'a str,
        from: &'a str,
        to: &'a str,
        now: i64,
    ) -> AuthFuture<'a, bool> {
        Box::pin(async move {
            let mut records = self.sessions.lock().map_err(|_| AuthError::Unavailable)?;
            let Some(record) = records
                .get_mut(id)
                .filter(|record| record.active(now) && record.cookie_id.as_deref() == Some(from))
            else {
                return Ok(false);
            };
            record.cookie_id = Some(to.to_owned());
            Ok(true)
        })
    }

    fn load<'a>(
        &'a self,
        id: &'a str,
        now: i64,
        touch: bool,
    ) -> AuthFuture<'a, Option<StoredAuthSession>> {
        Box::pin(async move {
            let mut records = self.sessions.lock().map_err(|_| AuthError::Unavailable)?;
            let Some(record) = records.get_mut(id).filter(|record| record.active(now)) else {
                return Ok(None);
            };
            if touch {
                record.info.last_seen_at = record.info.last_seen_at.max(now);
            }
            Ok(Some(record.clone()))
        })
    }

    fn list<'a>(&'a self, subject: &'a str, now: i64) -> AuthFuture<'a, Vec<StoredAuthSession>> {
        Box::pin(async move {
            Ok(self
                .sessions
                .lock()
                .map_err(|_| AuthError::Unavailable)?
                .values()
                .filter(|record| record.principal.subject == subject && record.active(now))
                .cloned()
                .collect())
        })
    }

    fn revoke<'a>(
        &'a self,
        subject: &'a str,
        scope: RevokeScope,
        _audit: &'a AuthAudit,
    ) -> AuthFuture<'a, u64> {
        Box::pin(async move {
            let mut records = self.sessions.lock().map_err(|_| AuthError::Unavailable)?;
            let before = records.len();
            records.retain(|_, record| {
                record.principal.subject != subject || !scope.matches(&record.info)
            });
            Ok((before - records.len()) as u64)
        })
    }

    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64> {
        Box::pin(async move {
            let mut records = self.sessions.lock().map_err(|_| AuthError::Unavailable)?;
            let ids = records
                .iter()
                .filter(|(_, record)| !record.active(now))
                .take(limit.min(10_000))
                .map(|(id, _)| id.clone())
                .collect::<Vec<_>>();
            for id in &ids {
                records.remove(id);
            }
            Ok(ids.len() as u64)
        })
    }
}
